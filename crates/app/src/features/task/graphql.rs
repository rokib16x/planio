//! GraphQL documents of the task views. Fragments are macros so each document
//! can `concat!` exactly the fragments it spreads (GraphQL rejects unused
//! fragments).
//!
//! Task selections hold only the list fields the views read (projects come
//! from the shell's global store; the task detail feature loads its own data).

macro_rules! color_fragment {
    () => {
        "fragment ColorFragment on Color { id name color createdAt updatedAt }\n"
    };
}
macro_rules! tag_fragment {
    () => {
        "fragment TagFragment on Tag { id name color { ...ColorFragment } createdAt updatedAt }\n"
    };
}
macro_rules! task_tag_fragment {
    () => {
        "fragment TaskTagFragment on TaskTag { id tagId taskId tag { ...TagFragment } createdAt updatedAt }\n"
    };
}
macro_rules! task_feed_fragment {
    () => {
        "fragment TaskFeedFragment on TaskFeed { id taskId teammateId description isPinned isFirst createdAt updatedAt }\n"
    };
}
macro_rules! task_like_fragment {
    () => {
        "fragment TaskLikeFragment on TaskLike { id taskId teammateId workspaceId createdAt updatedAt }\n"
    };
}
macro_rules! file_type_fragment {
    () => {
        "fragment FileTypeFragment on FileType { id name typeCode createdAt updatedAt }\n"
    };
}
macro_rules! task_file_fragment {
    () => {
        "fragment TaskFileFragment on TaskFile { id projectId taskId taskFeedId name src fileTypeId fileType { ...FileTypeFragment } attached createdAt updatedAt }\n"
    };
}
/// `TaskForListFragment` + its dependencies.
macro_rules! task_for_list_fragments {
    () => {
        concat!(
            "fragment TaskForListFragment on Task {
  id name description assigneeId
  taskFeeds { ...TaskFeedFragment }
  taskLikes { ...TaskLikeFragment }
  taskFiles { ...TaskFileFragment }
  taskTags { ...TaskTagFragment }
  subTasks { id name taskParentId isNew position }
  isNew taskParentId completedAt completed taskPriorityId dueDate dueTime createdBy createdAt updatedAt position
}
",
            task_feed_fragment!(),
            task_like_fragment!(),
            task_file_fragment!(),
            file_type_fragment!(),
            task_tag_fragment!(),
            tag_fragment!(),
            color_fragment!()
        )
    };
}
/// Project task rows of a task (no nested project; see the module docs).
macro_rules! project_tasks_field {
    () => {
        "projectTasks { id taskId projectId projectTaskSectionId position createdAt updatedAt }"
    };
}
/// `TeammateTaskFragment` trimmed to the list fields + `TaskForListFragment`.
macro_rules! teammate_task_fragments {
    () => {
        concat!(
            "fragment TeammateTaskFragment on TeammateTask {
  id taskId teammateId teammateTaskSectionId workspaceId position createdAt updatedAt
  task { ...TaskForListFragment ",
            project_tasks_field!(),
            " }
}
",
            task_for_list_fragments!()
        )
    };
}
/// `ProjectTaskFragment` trimmed to the list fields + `TaskForListFragment`.
macro_rules! project_task_fragments {
    () => {
        concat!(
            "fragment ProjectTaskFragment on ProjectTask {
  id taskId projectId projectTaskSectionId position createdAt updatedAt
  task { ...TaskForListFragment ",
            project_tasks_field!(),
            " }
}
",
            task_for_list_fragments!()
        )
    };
}
macro_rules! task_column_fragment {
    () => {
        "fragment TaskColumnFragment on TaskColumn { id name type createdAt updatedAt }\n"
    };
}
macro_rules! teammate_task_column_fragment {
    () => {
        concat!(
            "fragment TeammateTaskColumnFragment on TeammateTaskColumn { id teammateId width disabled customizable order taskColumnId taskColumn { ...TaskColumnFragment } createdAt updatedAt }\n",
            task_column_fragment!()
        )
    };
}
macro_rules! project_task_column_fragment {
    () => {
        concat!(
            "fragment ProjectTaskColumnFragment on ProjectTaskColumn { id projectId width disabled customizable order taskColumnId taskColumn { ...TaskColumnFragment } createdAt updatedAt }\n",
            task_column_fragment!()
        )
    };
}
macro_rules! list_status_fields {
    () => {
        "id taskListCompletedStatusId taskListCompletedStatus { id statusCode } taskListSortStatusId taskListSortStatus { id statusCode } createdAt updatedAt"
    };
}
macro_rules! teammate_task_section_fragment {
    () => {
        concat!(
            "fragment TeammateTaskSectionFragment on TeammateTaskSection { id name assigned teammateId position teammateTasks { ...TeammateTaskFragment } createdAt updatedAt }\n",
            teammate_task_fragments!()
        )
    };
}
macro_rules! project_task_section_fragment {
    () => {
        concat!(
            "fragment ProjectTaskSectionFragment on ProjectTaskSection { id name projectId position projectTasks { ...ProjectTaskFragment } createdAt updatedAt }\n",
            project_task_fragments!()
        )
    };
}

// ------------------------------------------------------------------ queries

pub const MY_TASKS_PAGE: &str = concat!(
    "query MyTasksPage($workspaceId: ID!, $teammateId: ID!) {
  teammateTaskSections(where: { teammateID: $teammateId, workspaceID: $workspaceId }) {
    edges { node {
      id name assigned teammateId position
      teammateTasks {
        id taskId teammateId teammateTaskSectionId position
        task { ...TaskForListFragment ",
    project_tasks_field!(),
    " }
        workspaceId createdAt updatedAt
      }
      createdAt updatedAt
    } }
  }
  teammateTaskColumns(where: { teammateID: $teammateId, workspaceID: $workspaceId }) {
    edges { node { ...TeammateTaskColumnFragment } }
  }
  teammateTaskListStatus(where: { teammateID: $teammateId, workspaceID: $workspaceId }) {
    ",
    list_status_fields!(),
    "
  }
}
",
    task_for_list_fragments!(),
    teammate_task_column_fragment!()
);

pub const PROJECTS_PAGE: &str = concat!(
    "query ProjectsPage($projectId: ID!) {
  projectTaskSections(where: { projectID: $projectId }) {
    edges { node {
      id name projectId position
      projectTasks {
        id taskId projectId projectTaskSectionId position
        task { ...TaskForListFragment ",
    project_tasks_field!(),
    " }
        createdAt updatedAt
      }
      createdAt updatedAt
    } }
  }
  projectTaskColumns(where: { projectID: $projectId }) {
    edges { node { ...ProjectTaskColumnFragment } }
  }
  projectTaskListStatus(where: { projectID: $projectId }) {
    ",
    list_status_fields!(),
    "
  }
}
",
    task_for_list_fragments!(),
    project_task_column_fragment!()
);

pub const TEAMMATE_TASK_TAB_STATUS: &str =
    "query TeammateTaskTabStatus($where: TeammateTaskTabStatusWhereInput) {
  teammateTaskTabStatus(where: $where) { id teammateId workspaceId statusCode createdAt updatedAt }
}";

pub const TASK_PRIORITIES: &str = concat!(
    "query TaskPriorities { taskPriorities { edges { node { id name priorityType color { ...ColorFragment } createdAt updatedAt } } } }\n",
    color_fragment!()
);

pub const TAGS: &str = concat!(
    "query Tags($first: Int, $where: TagWhereInput) { tags(first: $first, where: $where) { edges { node { ...TagFragment } } } }\n",
    tag_fragment!(),
    color_fragment!()
);

pub const SUB_TASKS: &str = concat!(
    "query SubTasks($where: TaskWhereInput) { tasks(where: $where) { edges { node { ...SubTaskForListFragment } } } }
fragment SubTaskForListFragment on Task {
  id name assigneeId
  taskFeeds { ...TaskFeedFragment }
  taskLikes { ...TaskLikeFragment }
  taskTags { ...TaskTagFragment }
  isNew taskParentId completedAt completed taskPriorityId dueDate dueTime createdBy createdAt updatedAt position
}
",
    task_feed_fragment!(),
    task_like_fragment!(),
    task_tag_fragment!(),
    tag_fragment!(),
    color_fragment!()
);

// ------------------------------------------------------------------ task mutations

pub const UPDATE_TASK: &str =
    "mutation UpdateTask($input: UpdateTaskInput!) { updateTask(input: $input) { id } }";

pub const ASSIGN_TASK: &str = concat!(
    "mutation AssignTask($input: AssignTaskInput!) { assignTask(input: $input) { teammateTask { ...TeammateTaskFragment } } }\n",
    teammate_task_fragments!()
);

pub const UNASSIGN_TASK: &str = "mutation UnassignTask($input: UnassignTaskInput!) { unassignTask(input: $input) { teammateTaskId } }";

pub const DELETE_TASK: &str = "mutation DeleteTask($input: DeleteTaskInput!) {
  deleteTask(input: $input) { teammateTask { id } projectTasks { id } deletedTask { id taskId workspaceId createdAt updatedAt } }
}";

pub const UNDELETE_TASK: &str = concat!(
    "mutation UndeleteTask($input: UndeleteTaskInput!) {
  undeleteTask(input: $input) { teammateTask { ...TeammateTaskFragment } projectTasks { id taskId projectId projectTaskSectionId position createdAt updatedAt } deletedTask { id } }
}
",
    teammate_task_fragments!()
);

pub const CREATE_TEAMMATE_TASK: &str = concat!(
    "mutation CreateTeammateTask($input: CreateTeammateTaskInput!) { createTeammateTask(input: $input) { ...TeammateTaskFragment } }\n",
    teammate_task_fragments!()
);

pub const UPDATE_TEAMMATE_TASK: &str = concat!(
    "mutation UpdateTeammateTask($input: UpdateTeammateTaskInput!) { updateTeammateTask(input: $input) { ...TeammateTaskFragment } }\n",
    teammate_task_fragments!()
);

pub const CREATE_PROJECT_TASK: &str = concat!(
    "mutation CreateProjectTask($input: CreateProjectTaskInput!) { createProjectTask(input: $input) { ...ProjectTaskFragment } }\n",
    project_task_fragments!()
);

pub const UPDATE_PROJECT_TASK: &str = concat!(
    "mutation UpdateProjectTask($input: UpdateProjectTaskInput!) { updateProjectTask(input: $input) { ...ProjectTaskFragment } }\n",
    project_task_fragments!()
);

pub const CREATE_PROJECT_TASK_BY_TASK_ID: &str = concat!(
    "mutation CreateProjectTaskByTaskId($input: CreateProjectTaskByTaskIDInput!) { createProjectTaskByTaskId(input: $input) { ...ProjectTaskFragment } }\n",
    project_task_fragments!()
);

pub const DELETE_PROJECT_TASK: &str = "mutation DeleteProjectTask($input: DeleteProjectTaskInput!) { deleteProjectTask(input: $input) { id } }";

pub const CREATE_TASK_TAG: &str = concat!(
    "mutation CreateTaskTag($input: CreateTaskTagInput!) { createTaskTag(input: $input) { ...TaskTagFragment } }\n",
    task_tag_fragment!(),
    tag_fragment!(),
    color_fragment!()
);

pub const DELETE_TASK_TAG: &str =
    "mutation DeleteTaskTag($input: DeleteTaskTagInput!) { deleteTaskTag(input: $input) { id } }";

pub const CREATE_TASK_LIKE: &str = concat!(
    "mutation CreateTaskLike($input: CreateTaskLikeInput!) { createTaskLike(input: $input) { ...TaskLikeFragment } }\n",
    task_like_fragment!()
);

pub const DELETE_TASK_LIKE: &str = "mutation DeleteTaskLike($input: DeleteTaskLikeInput!) { deleteTaskLike(input: $input) { id } }";

// ------------------------------------------------------------------ section mutations

pub const CREATE_TEAMMATE_TASK_SECTION: &str = concat!(
    "mutation CreateTeammateTaskSection($input: CreateTeammateTaskSectionInput!) { createTeammateTaskSection(input: $input) { ...TeammateTaskSectionFragment } }\n",
    teammate_task_section_fragment!()
);

pub const UPDATE_TEAMMATE_TASK_SECTION: &str = "mutation UpdateTeammateTaskSection($input: UpdateTeammateTaskSectionInput!) {
  updateTeammateTaskSection(input: $input) { id name assigned teammateId position createdAt updatedAt }
}";

pub const DELETE_TEAMMATE_TASK_SECTION: &str = "mutation DeleteTeammateTaskSection($input: DeleteTeammateTaskSectionInput!) { deleteTeammateTaskSection(input: $input) { id } }";

pub const DELETE_TEAMMATE_TASK_SECTION_AND_KEEP_TASKS: &str = "mutation DeleteTeammateTaskSectionAndKeepTasks($input: DeleteTeammateTaskSectionAndKeepTasksInput!) {
  deleteTeammateTaskSectionAndKeepTasks(input: $input) {
    teammateTaskIds
    teammateTaskSection { id teammateId name assigned workspaceId position createdAt updatedAt }
    keptTeammateTaskSection { id }
  }
}";

pub const DELETE_TEAMMATE_TASK_SECTION_AND_DELETE_TASKS: &str = "mutation DeleteTeammateTaskSectionAndDeleteTasks($input: DeleteTeammateTaskSectionAndDeleteTasksInput!) {
  deleteTeammateTaskSectionAndDeleteTasks(input: $input) {
    teammateTaskIds
    teammateTaskSection { id teammateId name assigned workspaceId position createdAt updatedAt }
    taskIds
  }
}";

pub const UNDELETE_TEAMMATE_TASK_SECTION_AND_KEEP_TASKS: &str = "mutation UndeleteTeammateTaskSectionAndKeepTasks($input: UndeleteTeammateTaskSectionAndKeepTasksInput!) {
  undeleteTeammateTaskSectionAndKeepTasks(input: $input) {
    teammateTaskSection { id name assigned teammateId position createdAt updatedAt }
    teammateTaskIds
  }
}";

pub const UNDELETE_TEAMMATE_TASK_SECTION_AND_DELETE_TASKS: &str = concat!(
    "mutation UndeleteTeammateTaskSectionAndDeleteTasks($input: UndeleteTeammateTaskSectionAndDeleteTasksInput!) {
  undeleteTeammateTaskSectionAndDeleteTasks(input: $input) { teammateTaskSection { ...TeammateTaskSectionFragment } }
}
",
    teammate_task_section_fragment!()
);

pub const CREATE_PROJECT_TASK_SECTION: &str = concat!(
    "mutation CreateProjectTaskSection($input: CreateProjectTaskSectionInput!) { createProjectTaskSection(input: $input) { ...ProjectTaskSectionFragment } }\n",
    project_task_section_fragment!()
);

pub const UPDATE_PROJECT_TASK_SECTION: &str =
    "mutation UpdateProjectTaskSection($input: UpdateProjectTaskSectionInput!) {
  updateProjectTaskSection(input: $input) { id name projectId position createdAt updatedAt }
}";

pub const DELETE_PROJECT_TASK_SECTION: &str = "mutation DeleteProjectTaskSection($input: DeleteProjectTaskSectionInput!) { deleteProjectTaskSection(input: $input) { id } }";

pub const DELETE_PROJECT_TASK_SECTION_AND_KEEP_TASKS: &str = "mutation DeleteProjectTaskSectionAndKeepTasks($input: DeleteProjectTaskSectionAndKeepTasksInput!) {
  deleteProjectTaskSectionAndKeepTasks(input: $input) {
    projectTaskIds
    projectTaskSection { id name projectId position createdAt updatedAt }
    keptProjectTaskSection { id }
  }
}";

pub const DELETE_PROJECT_TASK_SECTION_AND_DELETE_TASKS: &str = "mutation DeleteProjectTaskSectionAndDeleteTasks($input: DeleteProjectTaskSectionAndDeleteTasksInput!) {
  deleteProjectTaskSectionAndDeleteTasks(input: $input) {
    projectTaskIds
    projectTaskSection { id name projectId position createdAt updatedAt }
    taskIds
  }
}";

pub const UNDELETE_PROJECT_TASK_SECTION_AND_KEEP_TASKS: &str = "mutation UndeleteProjectTaskSectionAndKeepTasks($input: UndeleteProjectTaskSectionAndKeepTasksInput!) {
  undeleteProjectTaskSectionAndKeepTasks(input: $input) {
    projectTaskSection { id name projectId position createdAt updatedAt }
    projectTaskIds
  }
}";

pub const UNDELETE_PROJECT_TASK_SECTION_AND_DELETE_TASKS: &str = concat!(
    "mutation UndeleteProjectTaskSectionAndDeleteTasks($input: UndeleteProjectTaskSectionAndDeleteTasksInput!) {
  undeleteProjectTaskSectionAndDeleteTasks(input: $input) { projectTaskSection { ...ProjectTaskSectionFragment } }
}
",
    project_task_section_fragment!()
);

// ------------------------------------------------------------------ manual order

pub const MOVE_TEAMMATE_TASK: &str = "mutation MoveTeammateTask($input: MoveTeammateTaskInput!) {
  moveTeammateTask(input: $input) { id taskId teammateId teammateTaskSectionId workspaceId position createdAt updatedAt }
}";

pub const MOVE_PROJECT_TASK: &str = "mutation MoveProjectTask($input: MoveProjectTaskInput!) {
  moveProjectTask(input: $input) { id taskId projectId projectTaskSectionId position createdAt updatedAt }
}";

pub const MOVE_TEAMMATE_TASK_SECTION: &str = "mutation MoveTeammateTaskSection($input: MoveTeammateTaskSectionInput!) {
  moveTeammateTaskSection(input: $input) { id name assigned teammateId workspaceId position createdAt updatedAt }
}";

pub const MOVE_PROJECT_TASK_SECTION: &str =
    "mutation MoveProjectTaskSection($input: MoveProjectTaskSectionInput!) {
  moveProjectTaskSection(input: $input) { id name projectId position createdAt updatedAt }
}";

pub const MOVE_SUBTASK: &str = "mutation MoveSubtask($input: MoveSubtaskInput!) { moveSubtask(input: $input) { id taskParentId position } }";

// ------------------------------------------------------------------ list settings

pub const UPDATE_TEAMMATE_TASK_COLUMN: &str = concat!(
    "mutation UpdateTeammateTaskColumn($input: UpdateTeammateTaskColumnInput!) { updateTeammateTaskColumn(input: $input) { ...TeammateTaskColumnFragment } }\n",
    teammate_task_column_fragment!()
);

pub const UPDATE_TEAMMATE_TASK_COLUMN_ORDER: &str = concat!(
    "mutation UpdateTeammateTaskColumnOrder($input: UpdateTeammateTaskColumnOrderInput!) { updateTeammateTaskColumnOrder(input: $input) { ...TeammateTaskColumnFragment } }\n",
    teammate_task_column_fragment!()
);

pub const UPDATE_PROJECT_TASK_COLUMN: &str = concat!(
    "mutation UpdateProjectTaskColumn($input: UpdateProjectTaskColumnInput!) { updateProjectTaskColumn(input: $input) { ...ProjectTaskColumnFragment } }\n",
    project_task_column_fragment!()
);

pub const UPDATE_TEAMMATE_TASK_LIST_STATUS: &str = concat!(
    "mutation UpdateTeammateTaskListStatus($input: UpdateTeammateTaskListStatusInput!) { updateTeammateTaskListStatus(input: $input) { ",
    list_status_fields!(),
    " } }"
);

pub const UPDATE_TEAMMATE_TASK_TAB_STATUS: &str = "mutation UpdateTeammateTaskTabStatus($input: UpdateTeammateTaskTabStatusInput!) {
  updateTeammateTaskTabStatus(input: $input) { id teammateId workspaceId statusCode createdAt updatedAt }
}";

// ------------------------------------------------------------------ subscriptions

pub const TASK_UPDATED: &str = concat!(
    "subscription TaskUpdated($workspaceId: ID!, $requestId: String!) { taskUpdated(workspaceId: $workspaceId, requestId: $requestId) { ...TaskForListFragment ",
    project_tasks_field!(),
    " } }\n",
    task_for_list_fragments!()
);

pub const TASK_DELETED: &str = "subscription TaskDeleted($workspaceId: ID!, $requestId: String!) {
  taskDeleted(workspaceId: $workspaceId, requestId: $requestId) { teammateTask { id } projectTasks { id } deletedTask { id taskId workspaceId createdAt updatedAt } }
}";

pub const TASK_UNDELETED: &str = concat!(
    "subscription TaskUndeleted($workspaceId: ID!, $requestId: String!) {
  taskUndeleted(workspaceId: $workspaceId, requestId: $requestId) { teammateTask { ...TeammateTaskFragment } projectTasks { id taskId projectId projectTaskSectionId position createdAt updatedAt } deletedTask { id } }
}
",
    teammate_task_fragments!()
);

pub const TASK_ASSIGNED: &str = concat!(
    "subscription TaskAssigned($workspaceId: ID!, $requestId: String!) { taskAssigned(workspaceId: $workspaceId, requestId: $requestId) { teammateTask { ...TeammateTaskFragment } } }\n",
    teammate_task_fragments!()
);

pub const TASK_UNASSIGNED: &str =
    "subscription TaskUnassigned($workspaceId: ID!, $requestId: String!) {
  taskUnassigned(workspaceId: $workspaceId, requestId: $requestId) { task { id } teammateTaskId }
}";

pub const TASK_TAG_CREATED: &str = concat!(
    "subscription TaskTagCreated($workspaceId: ID!, $requestId: String!) { taskTagCreated(workspaceId: $workspaceId, requestId: $requestId) { ...TaskTagFragment } }\n",
    task_tag_fragment!(),
    tag_fragment!(),
    color_fragment!()
);

pub const TASK_TAG_DELETED: &str = "subscription TaskTagDeleted($workspaceId: ID!, $requestId: String!) { taskTagDeleted(workspaceId: $workspaceId, requestId: $requestId) { id } }";

pub const TASK_LIKE_CREATED: &str = concat!(
    "subscription TaskLikeCreated($workspaceId: ID!, $requestId: String!) { taskLikeCreated(workspaceId: $workspaceId, requestId: $requestId) { ...TaskLikeFragment } }\n",
    task_like_fragment!()
);

pub const TASK_LIKE_DELETED: &str = concat!(
    "subscription TaskLikeDeleted($workspaceId: ID!, $requestId: String!) { taskLikeDeleted(workspaceId: $workspaceId, requestId: $requestId) { ...TaskLikeFragment } }\n",
    task_like_fragment!()
);

pub const TEAMMATE_TASK_CREATED: &str = concat!(
    "subscription TeammateTaskCreated($workspaceId: ID!, $teammateId: ID!, $requestId: String!) {
  teammateTaskCreated(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { ...TeammateTaskFragment }
}
",
    teammate_task_fragments!()
);

pub const TEAMMATE_TASK_UPDATED: &str = concat!(
    "subscription TeammateTaskUpdated($workspaceId: ID!, $teammateId: ID!, $requestId: String!) {
  teammateTaskUpdated(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { ...TeammateTaskFragment }
}
",
    teammate_task_fragments!()
);

pub const TEAMMATE_TASK_DELETED: &str = "subscription TeammateTaskDeleted($workspaceId: ID!, $teammateId: ID!, $requestId: String!) {
  teammateTaskDeleted(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { id }
}";

pub const TEAMMATE_TASK_SECTION_CREATED: &str = concat!(
    "subscription TeammateTaskSectionCreated($workspaceId: ID!, $teammateId: ID!, $requestId: String!) {
  teammateTaskSectionCreated(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { ...TeammateTaskSectionFragment }
}
",
    teammate_task_section_fragment!()
);

pub const TEAMMATE_TASK_SECTION_UPDATED: &str = "subscription TeammateTaskSectionUpdated($teammateId: ID!, $workspaceId: ID!, $requestId: String!) {
  teammateTaskSectionUpdated(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { id name assigned teammateId position createdAt updatedAt }
}";

pub const TEAMMATE_TASK_SECTION_DELETED: &str = "subscription TeammateTaskSectionDeleted($teammateId: ID!, $workspaceId: ID!, $requestId: String!) {
  teammateTaskSectionDeleted(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) { id }
}";

pub const TEAMMATE_TASK_SECTION_DELETED_AND_KEEP_TASKS: &str = "subscription teammateTaskSectionDeletedAndKeepTasks($teammateId: ID!, $workspaceId: ID!, $requestId: String!) {
  teammateTaskSectionDeletedAndKeepTasks(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) {
    teammateTaskSection { id } keptTeammateTaskSection { id } teammateTaskIds
  }
}";

pub const TEAMMATE_TASK_SECTION_DELETED_AND_DELETE_TASKS: &str = "subscription teammateTaskSectionDeletedAndDeleteTasks($teammateId: ID!, $workspaceId: ID!, $requestId: String!) {
  teammateTaskSectionDeletedAndDeleteTasks(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) {
    teammateTaskSection { id } teammateTaskIds
  }
}";

pub const TEAMMATE_TASK_SECTION_UNDELETED_AND_KEEP_TASKS: &str = "subscription TeammateTaskSectionUndeletedAndKeepTasks($teammateId: ID!, $workspaceId: ID!, $requestId: String!) {
  teammateTaskSectionUndeletedAndKeepTasks(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) {
    teammateTaskSection { id name assigned teammateId position createdAt updatedAt } teammateTaskIds
  }
}";

pub const TEAMMATE_TASK_SECTION_UNDELETED_AND_DELETE_TASKS: &str = concat!(
    "subscription TeammateTaskSectionUndeletedAndDeleteTasks($teammateId: ID!, $workspaceId: ID!, $requestId: String!) {
  teammateTaskSectionUndeletedAndDeleteTasks(teammateId: $teammateId, workspaceId: $workspaceId, requestId: $requestId) {
    teammateTaskSection { ...TeammateTaskSectionFragment }
  }
}
",
    teammate_task_section_fragment!()
);

pub const PROJECT_TASK_CREATED: &str = concat!(
    "subscription ProjectTaskCreated($workspaceId: ID!, $requestId: String!) { projectTaskCreated(workspaceId: $workspaceId, requestId: $requestId) { ...ProjectTaskFragment } }\n",
    project_task_fragments!()
);

pub const PROJECT_TASK_CREATED_BY_TASK_ID: &str = concat!(
    "subscription ProjectTaskCreatedByTaskId($workspaceId: ID!, $requestId: String!) { projectTaskCreatedByTaskId(workspaceId: $workspaceId, requestId: $requestId) { ...ProjectTaskFragment } }\n",
    project_task_fragments!()
);

pub const PROJECT_TASK_UPDATED: &str = concat!(
    "subscription ProjectTaskUpdated($workspaceId: ID!, $requestId: String!) { projectTaskUpdated(workspaceId: $workspaceId, requestId: $requestId) { ...ProjectTaskFragment } }\n",
    project_task_fragments!()
);

pub const PROJECT_TASK_DELETED: &str = "subscription ProjectTaskDeleted($workspaceId: ID!, $requestId: String!) { projectTaskDeleted(workspaceId: $workspaceId, requestId: $requestId) { id } }";

pub const PROJECT_TASK_SECTION_CREATED: &str = concat!(
    "subscription ProjectTaskSectionCreated($workspaceId: ID!, $requestId: String!) { projectTaskSectionCreated(workspaceId: $workspaceId, requestId: $requestId) { ...ProjectTaskSectionFragment } }\n",
    project_task_section_fragment!()
);

pub const PROJECT_TASK_SECTION_UPDATED: &str = "subscription ProjectTaskSectionUpdated($workspaceId: ID!, $requestId: String!) {
  projectTaskSectionUpdated(workspaceId: $workspaceId, requestId: $requestId) { id name projectId position createdAt updatedAt }
}";

pub const PROJECT_TASK_SECTION_DELETED: &str = "subscription ProjectTaskSectionDeleted($workspaceId: ID!, $requestId: String!) { projectTaskSectionDeleted(workspaceId: $workspaceId, requestId: $requestId) { id } }";

pub const PROJECT_TASK_SECTION_DELETED_AND_KEEP_TASKS: &str =
    "subscription projectTaskSectionDeletedAndKeepTasks($workspaceId: ID!, $requestId: String!) {
  projectTaskSectionDeletedAndKeepTasks(workspaceId: $workspaceId, requestId: $requestId) {
    projectTaskSection { id } keptProjectTaskSection { id } projectTaskIds
  }
}";

pub const PROJECT_TASK_SECTION_DELETED_AND_DELETE_TASKS: &str = "subscription projectTaskSectionDeletedAndDeleteTasks($workspaceId: ID!, $requestId: String!) {
  projectTaskSectionDeletedAndDeleteTasks(workspaceId: $workspaceId, requestId: $requestId) { projectTaskSection { id } projectTaskIds }
}";

pub const PROJECT_TASK_SECTION_UNDELETED_AND_KEEP_TASKS: &str =
    "subscription ProjectTaskSectionUndeletedAndKeepTasks($workspaceId: ID!, $requestId: String!) {
  projectTaskSectionUndeletedAndKeepTasks(workspaceId: $workspaceId, requestId: $requestId) {
    projectTaskSection { id name projectId position createdAt updatedAt } projectTaskIds
  }
}";

pub const PROJECT_TASK_SECTION_UNDELETED_AND_DELETE_TASKS: &str = concat!(
    "subscription ProjectTaskSectionUndeletedAndDeleteTasks($workspaceId: ID!, $requestId: String!) {
  projectTaskSectionUndeletedAndDeleteTasks(workspaceId: $workspaceId, requestId: $requestId) { projectTaskSection { ...ProjectTaskSectionFragment } }
}
",
    project_task_section_fragment!()
);

pub const TEAMMATE_TASK_COLUMN_UPDATED: &str = concat!(
    "subscription TeammateTaskColumnUpdated($id: ID!, $requestId: String!) { teammateTaskColumnUpdated(id: $id, requestId: $requestId) { ...TeammateTaskColumnFragment } }\n",
    teammate_task_column_fragment!()
);

pub const TEAMMATE_TASK_LIST_STATUS_UPDATED: &str = concat!(
    "subscription TeammateTaskListStatusUpdated($id: ID!, $requestId: String!) { teammateTaskListStatusUpdated(id: $id, requestId: $requestId) { ",
    list_status_fields!(),
    " } }"
);

pub const TEAMMATE_TASK_TAB_STATUS_UPDATED: &str = "subscription TeammateTaskTabStatusUpdated($id: ID!, $requestId: String!) {
  teammateTaskTabStatusUpdated(id: $id, requestId: $requestId) { id teammateId workspaceId statusCode createdAt updatedAt }
}";
