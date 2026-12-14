//! GraphQL documents used by the task detail (fragments are macros so documents
//! can be assembled with `concat!`).

macro_rules! teammate_fragment {
    () => {
        "fragment TeammateFragment on Teammate {
  id
  name
  image
  email
  createdAt
  updatedAt
}
"
    };
}

macro_rules! project_teammate_fragment {
    () => {
        "fragment ProjectTeammateFragment on ProjectTeammate {
  id
  isOwner
  role
  projectId
  teammateId
  teammate {
    ...TeammateFragment
  }
  createdAt
  updatedAt
}
"
    };
}

macro_rules! project_fragment {
    () => {
        "fragment ProjectFragment on Project {
  id
  name
  projectBaseColorId
  projectLightColorId
  projectIconId
  description
  descriptionTitle
  projectTeammates {
    ...ProjectTeammateFragment
  }
  dueDate
  createdBy
  createdAt
  updatedAt
}
"
    };
}

macro_rules! color_fragment {
    () => {
        "fragment ColorFragment on Color {
  id
  name
  color
  createdAt
  updatedAt
}
"
    };
}

macro_rules! tag_fragment {
    () => {
        "fragment TagFragment on Tag {
  id
  name
  color {
    ...ColorFragment
  }
  createdAt
  updatedAt
}
"
    };
}

macro_rules! task_tag_fragment {
    () => {
        "fragment TaskTagFragment on TaskTag {
  id
  tagId
  taskId
  tag {
    ...TagFragment
  }
  createdAt
  updatedAt
}
"
    };
}

macro_rules! task_feed_fragment {
    () => {
        "fragment TaskFeedFragment on TaskFeed {
  id
  taskId
  teammateId
  description
  isPinned
  isFirst
  createdAt
  updatedAt
}
"
    };
}

macro_rules! task_like_fragment {
    () => {
        "fragment TaskLikeFragment on TaskLike {
  id
  taskId
  teammateId
  workspaceId
  createdAt
  updatedAt
}
"
    };
}

macro_rules! task_feed_like_fragment {
    () => {
        "fragment TaskFeedLikeFragment on TaskFeedLike {
  id
  taskId
  teammateId
  taskFeedId
  createdAt
  updatedAt
}
"
    };
}

macro_rules! file_type_fragment {
    () => {
        "fragment FileTypeFragment on FileType {
  id
  name
  typeCode
  createdAt
  updatedAt
}
"
    };
}

macro_rules! task_file_fragment {
    () => {
        "fragment TaskFileFragment on TaskFile {
  id
  projectId
  taskId
  taskFeedId
  name
  src
  fileTypeId
  fileType {
    ...FileTypeFragment
  }
  attached
  createdAt
  updatedAt
}
"
    };
}

macro_rules! task_collaborator_fragment {
    () => {
        "fragment TaskCollaboratorFragment on TaskCollaborator {
  id
  taskId
  teammateId
  teammate {
    ...TeammateFragment
  }
  createdAt
  updatedAt
}
"
    };
}

macro_rules! sub_task_fragment {
    () => {
        "fragment SubTaskFragment on Task {
  id
  name
  assigneeId
  isNew
  taskParentId
  position
  completedAt
  completed
  taskPriorityId
  dueDate
  dueTime
  createdBy
  createdAt
  updatedAt
}
"
    };
}

macro_rules! parent_task_fragment {
    () => {
        "fragment ParentTaskFragment on Task {
  id
  name
  assigneeId
  isNew
  taskParentId
  completedAt
  completed
  taskPriorityId
  dueDate
  dueTime
  createdBy
  createdAt
  updatedAt
}
"
    };
}

macro_rules! task_fragment_body {
    () => {
        "fragment TaskFragment on Task {
  id
  name
  description
  assigneeId
  taskFeeds {
    ...TaskFeedFragment
  }
  taskLikes {
    ...TaskLikeFragment
  }
  taskFeedLikes {
    ...TaskFeedLikeFragment
  }
  taskFiles {
    ...TaskFileFragment
  }
  taskTags {
    ...TaskTagFragment
  }
  taskCollaborators {
    ...TaskCollaboratorFragment
  }
  subTasks {
    ...SubTaskFragment
  }
  parentTask {
    ...ParentTaskFragment
  }
  projectTasks {
    id
    taskId
    projectId
    projectTaskSectionId
    position
    project {
      ...ProjectFragment
    }
    createdAt
    updatedAt
  }
  isNew
  taskParentId
  position
  completedAt
  completed
  taskPriorityId
  dueDate
  dueTime
  createdBy
  createdAt
  updatedAt
}
"
    };
}

/// `TaskFragment` with every fragment it spreads.
macro_rules! task_fragment {
    () => {
        concat!(
            task_fragment_body!(),
            task_feed_fragment!(),
            task_like_fragment!(),
            task_feed_like_fragment!(),
            task_file_fragment!(),
            file_type_fragment!(),
            task_tag_fragment!(),
            tag_fragment!(),
            color_fragment!(),
            task_collaborator_fragment!(),
            teammate_fragment!(),
            sub_task_fragment!(),
            parent_task_fragment!(),
            project_fragment!(),
            project_teammate_fragment!(),
        )
    };
}

macro_rules! teammate_task_fragment {
    () => {
        "fragment TeammateTaskFragment on TeammateTask {
  id
  taskId
  teammateId
  teammateTaskSectionId
  position
  task {
    ...TaskFragment
  }
  workspaceId
  createdAt
  updatedAt
}
"
    };
}

macro_rules! project_task_fragment {
    () => {
        "fragment ProjectTaskFragment on ProjectTask {
  id
  taskId
  projectId
  projectTaskSectionId
  position
  project {
    ...ProjectFragment
  }
  task {
    ...TaskFragment
  }
  createdAt
  updatedAt
}
"
    };
}

macro_rules! deleted_task_fragment {
    () => {
        "fragment DeletedTaskFragment on DeletedTask {
  id
  taskId
  task {
    ...TaskFragment
  }
  workspaceId
  createdAt
  updatedAt
}
"
    };
}

macro_rules! task_priority_fragment {
    () => {
        "fragment TaskPriorityFragment on TaskPriority {
  id
  name
  priorityType
  color {
    ...ColorFragment
  }
  createdAt
  updatedAt
}
"
    };
}

/// Reorder a subtask under its parent (manual order).
pub const MOVE_SUBTASK: &str = "mutation MoveSubtask($input: MoveSubtaskInput!) { moveSubtask(input: $input) { id taskParentId position } }";

// ------------------------------------------------------------------ queries

/// The `Task` query.
pub const TASK: &str = concat!(
    "query Task($where: TaskWhereInput) {
  task(where: $where) {
    ...TaskFragment
  }
}
",
    task_fragment!()
);

/// The `ProjectTaskSections` query.
pub const PROJECT_TASK_SECTIONS: &str = concat!(
    "query ProjectTaskSections(
  $after: Cursor
  $before: Cursor
  $first: Int
  $last: Int
  $where: ProjectTaskSectionWhereInput
) {
  projectTaskSections(
    after: $after
    before: $before
    first: $first
    last: $last
    where: $where
  ) {
    edges {
      node {
        id
        name
        projectId
        position
        project {
          ...ProjectFragment
        }
        createdAt
        updatedAt
      }
    }
  }
}
",
    project_fragment!(),
    project_teammate_fragment!(),
    teammate_fragment!()
);

/// The `Tags` query.
pub const TAGS: &str = concat!(
    "query Tags(
  $after: Cursor
  $before: Cursor
  $first: Int
  $last: Int
  $where: TagWhereInput
) {
  tags(
    after: $after
    before: $before
    first: $first
    last: $last
    where: $where
  ) {
    edges {
      node {
        ...TagFragment
      }
    }
  }
}
",
    tag_fragment!(),
    color_fragment!()
);

/// The `TaskPriorities` query.
pub const TASK_PRIORITIES: &str = concat!(
    "query TaskPriorities(
  $after: Cursor
  $before: Cursor
  $first: Int
  $last: Int
  $where: TaskPriorityWhereInput
) {
  taskPriorities(
    after: $after
    before: $before
    first: $first
    last: $last
    where: $where
  ) {
    edges {
      node {
        ...TaskPriorityFragment
      }
    }
  }
}
",
    task_priority_fragment!(),
    color_fragment!()
);

/// `deleteTaskFile`: returns the removed row for Undo.
pub const DELETE_TASK_FILE: &str = concat!(
    "mutation DeleteTaskFile($input: DeleteTaskFileInput!) {
  deleteTaskFile(input: $input) {
    ...TaskFileFragment
  }
}
",
    task_file_fragment!(),
    file_type_fragment!()
);

/// `undeleteTaskFile`.
pub const UNDELETE_TASK_FILE: &str = "mutation UndeleteTaskFile($input: UndeleteTaskFileInput!) {
  undeleteTaskFile(input: $input) {
    id
  }
}";

/// `taskFileCreated(workspaceId:)`: created, uploaded or restored files.
pub const TASK_FILE_CREATED: &str = concat!(
    "subscription TaskFileCreated($workspaceId: ID!, $requestId: String!) {
  taskFileCreated(workspaceId: $workspaceId, requestId: $requestId) {
    ...TaskFileFragment
  }
}
",
    task_file_fragment!(),
    file_type_fragment!()
);

/// `taskFileDeleted(workspaceId:)`.
pub const TASK_FILE_DELETED: &str =
    "subscription TaskFileDeleted($workspaceId: ID!, $requestId: String!) {
  taskFileDeleted(workspaceId: $workspaceId, requestId: $requestId) {
    id
  }
}";

// ------------------------------------------------------------------ mutations

/// The `UpdateTask` mutation.
pub const UPDATE_TASK: &str = "mutation UpdateTask($input: UpdateTaskInput!) {
  updateTask(input: $input) {
    id
  }
}";

/// The `AssignTask` mutation.
pub const ASSIGN_TASK: &str = concat!(
    "mutation AssignTask($input: AssignTaskInput!) {
  assignTask(input: $input) {
    teammateTask {
      ...TeammateTaskFragment
    }
  }
}
",
    teammate_task_fragment!(),
    task_fragment!()
);

/// The `UnassignTask` mutation.
pub const UNASSIGN_TASK: &str = "mutation UnassignTask($input: UnassignTaskInput!) {
  unassignTask(input: $input) {
    teammateTaskId
  }
}";

/// The `CreateTask` mutation.
pub const CREATE_TASK: &str = concat!(
    "mutation CreateTask($input: CreateTaskInput!) {
  createTask(input: $input) {
    ...TaskFragment
  }
}
",
    task_fragment!()
);

/// The `DeleteTask` mutation.
pub const DELETE_TASK: &str = concat!(
    "mutation DeleteTask($input: DeleteTaskInput!) {
  deleteTask(input: $input) {
    teammateTask {
      id
    }
    projectTasks {
      id
    }
    deletedTask {
      ...DeletedTaskFragment
    }
  }
}
",
    deleted_task_fragment!(),
    task_fragment!()
);

/// The `UndeleteTask` mutation.
pub const UNDELETE_TASK: &str = concat!(
    "mutation UndeleteTask($input: UndeleteTaskInput!) {
  undeleteTask(input: $input) {
    teammateTask {
      ...TeammateTaskFragment
    }
    projectTasks {
      ...ProjectTaskFragment
    }
    deletedTask {
      id
    }
  }
}
",
    teammate_task_fragment!(),
    project_task_fragment!(),
    task_fragment!()
);

/// The `CreateTaskFeed` mutation.
pub const CREATE_TASK_FEED: &str = concat!(
    "mutation CreateTaskFeed($input: CreateTaskFeedInput!) {
  createTaskFeed(input: $input) {
    ...TaskFeedFragment
  }
}
",
    task_feed_fragment!()
);

/// The `UpdateTaskFeed` mutation.
pub const UPDATE_TASK_FEED: &str = concat!(
    "mutation UpdateTaskFeed($input: UpdateTaskFeedInput!) {
  updateTaskFeed(input: $input) {
    ...TaskFeedFragment
  }
}
",
    task_feed_fragment!()
);

/// The `DeleteTaskFeed` mutation.
pub const DELETE_TASK_FEED: &str = concat!(
    "mutation DeleteTaskFeed($input: DeleteTaskFeedInput!) {
  deleteTaskFeed(input: $input) {
    taskFeed {
      ...TaskFeedFragment
    }
    taskFeedLikes {
      ...TaskFeedLikeFragment
    }
    taskFiles {
      ...TaskFileFragment
    }
  }
}
",
    task_feed_fragment!(),
    task_feed_like_fragment!(),
    task_file_fragment!(),
    file_type_fragment!()
);

/// The `UndeleteTaskFeed` mutation.
pub const UNDELETE_TASK_FEED: &str = concat!(
    "mutation UndeleteTaskFeed($input: UndeleteTaskFeedInput!) {
  undeleteTaskFeed(input: $input) {
    taskFeed {
      ...TaskFeedFragment
    }
    taskFeedLikes {
      ...TaskFeedLikeFragment
    }
    taskFiles {
      ...TaskFileFragment
    }
  }
}
",
    task_feed_fragment!(),
    task_feed_like_fragment!(),
    task_file_fragment!(),
    file_type_fragment!()
);

/// The `CreateTaskLike` mutation.
pub const CREATE_TASK_LIKE: &str = concat!(
    "mutation CreateTaskLike($input: CreateTaskLikeInput!) {
  createTaskLike(input: $input) {
    ...TaskLikeFragment
  }
}
",
    task_like_fragment!()
);

/// The `DeleteTaskLike` mutation.
pub const DELETE_TASK_LIKE: &str = concat!(
    "mutation DeleteTaskLike($input: DeleteTaskLikeInput!) {
  deleteTaskLike(input: $input) {
    ...TaskLikeFragment
  }
}
",
    task_like_fragment!()
);

/// The `CreateTaskFeedLike` mutation.
pub const CREATE_TASK_FEED_LIKE: &str = concat!(
    "mutation CreateTaskFeedLike($input: CreateTaskFeedLikeInput!) {
  createTaskFeedLike(input: $input) {
    ...TaskFeedLikeFragment
  }
}
",
    task_feed_like_fragment!()
);

/// The `DeleteTaskFeedLike` mutation.
pub const DELETE_TASK_FEED_LIKE: &str = concat!(
    "mutation DeleteTaskFeedLike($input: DeleteTaskFeedLikeInput!) {
  deleteTaskFeedLike(input: $input) {
    ...TaskFeedLikeFragment
  }
}
",
    task_feed_like_fragment!()
);

/// The `CreateTaskCollaborator` mutation.
pub const CREATE_TASK_COLLABORATOR: &str = concat!(
    "mutation CreateTaskCollaborator($input: CreateTaskCollaboratorInput!) {
  createTaskCollaborator(input: $input) {
    ...TaskCollaboratorFragment
  }
}
",
    task_collaborator_fragment!(),
    teammate_fragment!()
);

/// The `DeleteTaskCollaborator` mutation.
pub const DELETE_TASK_COLLABORATOR: &str =
    "mutation DeleteTaskCollaborator($input: DeleteTaskCollaboratorInput!) {
  deleteTaskCollaborator(input: $input) {
    id
  }
}";

/// The `CreateTaskTag` mutation.
pub const CREATE_TASK_TAG: &str = concat!(
    "mutation CreateTaskTag($input: CreateTaskTagInput!) {
  createTaskTag(input: $input) {
    ...TaskTagFragment
  }
}
",
    task_tag_fragment!(),
    tag_fragment!(),
    color_fragment!()
);

/// The `DeleteTaskTag` mutation.
pub const DELETE_TASK_TAG: &str = "mutation DeleteTaskTag($input: DeleteTaskTagInput!) {
  deleteTaskTag(input: $input) {
    id
  }
}";

/// `createTag` ("Create tag" in the tag search).
pub const CREATE_TAG: &str = concat!(
    "mutation CreateTag($input: CreateTagInput!) {
  createTag(input: $input) {
    ...TagFragment
  }
}
",
    tag_fragment!(),
    color_fragment!()
);

/// The `CreateProjectTaskByTaskId` mutation.
pub const CREATE_PROJECT_TASK_BY_TASK_ID: &str = concat!(
    "mutation CreateProjectTaskByTaskId($input: CreateProjectTaskByTaskIDInput!) {
  createProjectTaskByTaskId(input: $input) {
    ...ProjectTaskFragment
  }
}
",
    project_task_fragment!(),
    task_fragment!()
);

/// The `UpdateProjectTask` mutation.
pub const UPDATE_PROJECT_TASK: &str = concat!(
    "mutation UpdateProjectTask($input: UpdateProjectTaskInput!) {
  updateProjectTask(input: $input) {
    ...ProjectTaskFragment
  }
}
",
    project_task_fragment!(),
    task_fragment!()
);

/// The `DeleteProjectTask` mutation.
pub const DELETE_PROJECT_TASK: &str =
    "mutation DeleteProjectTask($input: DeleteProjectTaskInput!) {
  deleteProjectTask(input: $input) {
    id
  }
}";

// ------------------------------------------------------------------ subscriptions

/// The `TaskUpdated` subscription.
pub const TASK_UPDATED: &str = concat!(
    "subscription TaskUpdated($workspaceId: ID!, $requestId: String!) {
  taskUpdated(workspaceId: $workspaceId, requestId: $requestId) {
    ...TaskFragment
  }
}
",
    task_fragment!()
);

/// The `TaskDeleted` subscription.
pub const TASK_DELETED: &str = concat!(
    "subscription TaskDeleted($workspaceId: ID!, $requestId: String!) {
  taskDeleted(workspaceId: $workspaceId, requestId: $requestId) {
    teammateTask {
      id
    }
    projectTasks {
      id
    }
    deletedTask {
      ...DeletedTaskFragment
    }
  }
}
",
    deleted_task_fragment!(),
    task_fragment!()
);

/// The `TaskUndeleted` subscription.
pub const TASK_UNDELETED: &str = concat!(
    "subscription TaskUndeleted($workspaceId: ID!, $requestId: String!) {
  taskUndeleted(workspaceId: $workspaceId, requestId: $requestId) {
    teammateTask {
      ...TeammateTaskFragment
    }
    projectTasks {
      ...ProjectTaskFragment
    }
    deletedTask {
      id
    }
  }
}
",
    teammate_task_fragment!(),
    project_task_fragment!(),
    task_fragment!()
);

/// The `TaskAssigned` subscription.
pub const TASK_ASSIGNED: &str = concat!(
    "subscription TaskAssigned($workspaceId: ID!, $requestId: String!) {
  taskAssigned(workspaceId: $workspaceId, requestId: $requestId) {
    teammateTask {
      ...TeammateTaskFragment
    }
  }
}
",
    teammate_task_fragment!(),
    task_fragment!()
);

/// The `TaskUnassigned` subscription.
pub const TASK_UNASSIGNED: &str =
    "subscription TaskUnassigned($workspaceId: ID!, $requestId: String!) {
  taskUnassigned(workspaceId: $workspaceId, requestId: $requestId) {
    task {
      id
    }
    teammateTaskId
  }
}";

/// The `TaskFeedCreated` subscription.
pub const TASK_FEED_CREATED: &str = concat!(
    "subscription TaskFeedCreated($workspaceId: ID!, $requestId: String!) {
  taskFeedCreated(workspaceId: $workspaceId, requestId: $requestId) {
    ...TaskFeedFragment
  }
}
",
    task_feed_fragment!()
);

/// The `TaskFeedUpdated` subscription.
pub const TASK_FEED_UPDATED: &str = concat!(
    "subscription TaskFeedUpdated($workspaceId: ID!, $requestId: String!) {
  taskFeedUpdated(workspaceId: $workspaceId, requestId: $requestId) {
    ...TaskFeedFragment
  }
}
",
    task_feed_fragment!()
);

/// The `TaskFeedDeleted` subscription.
pub const TASK_FEED_DELETED: &str = concat!(
    "subscription TaskFeedDeleted($workspaceId: ID!, $requestId: String!) {
  taskFeedDeleted(workspaceId: $workspaceId, requestId: $requestId) {
    taskFeed {
      ...TaskFeedFragment
    }
    taskFiles {
      ...TaskFileFragment
    }
    taskFeedLikes {
      ...TaskFeedLikeFragment
    }
  }
}
",
    task_feed_fragment!(),
    task_file_fragment!(),
    file_type_fragment!(),
    task_feed_like_fragment!()
);

/// The `TaskFeedLikeCreated` subscription.
pub const TASK_FEED_LIKE_CREATED: &str = concat!(
    "subscription TaskFeedLikeCreated($workspaceId: ID!, $requestId: String!) {
  taskFeedLikeCreated(workspaceId: $workspaceId, requestId: $requestId) {
    ...TaskFeedLikeFragment
  }
}
",
    task_feed_like_fragment!()
);

/// The `TaskFeedLikeDeleted` subscription.
pub const TASK_FEED_LIKE_DELETED: &str = concat!(
    "subscription TaskFeedLikeDeleted($workspaceId: ID!, $requestId: String!) {
  taskFeedLikeDeleted(workspaceId: $workspaceId, requestId: $requestId) {
    ...TaskFeedLikeFragment
  }
}
",
    task_feed_like_fragment!()
);

/// The `TaskLikeCreated` subscription.
pub const TASK_LIKE_CREATED: &str = concat!(
    "subscription TaskLikeCreated($workspaceId: ID!, $requestId: String!) {
  taskLikeCreated(workspaceId: $workspaceId, requestId: $requestId) {
    ...TaskLikeFragment
  }
}
",
    task_like_fragment!()
);

/// The `TaskLikeDeleted` subscription.
pub const TASK_LIKE_DELETED: &str = concat!(
    "subscription TaskLikeDeleted($workspaceId: ID!, $requestId: String!) {
  taskLikeDeleted(workspaceId: $workspaceId, requestId: $requestId) {
    ...TaskLikeFragment
  }
}
",
    task_like_fragment!()
);

/// The `TaskTagCreated` subscription.
pub const TASK_TAG_CREATED: &str = concat!(
    "subscription TaskTagCreated($workspaceId: ID!, $requestId: String!) {
  taskTagCreated(workspaceId: $workspaceId, requestId: $requestId) {
    ...TaskTagFragment
  }
}
",
    task_tag_fragment!(),
    tag_fragment!(),
    color_fragment!()
);

/// The `TaskTagDeleted` subscription.
pub const TASK_TAG_DELETED: &str =
    "subscription TaskTagDeleted($workspaceId: ID!, $requestId: String!) {
  taskTagDeleted(workspaceId: $workspaceId, requestId: $requestId) {
    id
  }
}";

/// The `TaskCollaboratorCreated` subscription.
pub const TASK_COLLABORATOR_CREATED: &str = concat!(
    "subscription TaskCollaboratorCreated($workspaceId: ID!, $requestId: String!) {
  taskCollaboratorCreated(workspaceId: $workspaceId, requestId: $requestId) {
    ...TaskCollaboratorFragment
  }
}
",
    task_collaborator_fragment!(),
    teammate_fragment!()
);

/// The `TaskCollaboratorDeleted` subscription.
pub const TASK_COLLABORATOR_DELETED: &str =
    "subscription TaskCollaboratorDeleted($workspaceId: ID!, $requestId: String!) {
  taskCollaboratorDeleted(workspaceId: $workspaceId, requestId: $requestId) {
    id
  }
}";

/// The `ProjectTaskCreatedByTaskId` subscription.
pub const PROJECT_TASK_CREATED_BY_TASK_ID: &str = concat!(
    "subscription ProjectTaskCreatedByTaskId(
  $workspaceId: ID!
  $requestId: String!
) {
  projectTaskCreatedByTaskId(workspaceId: $workspaceId, requestId: $requestId) {
    ...ProjectTaskFragment
  }
}
",
    project_task_fragment!(),
    task_fragment!()
);

/// The `ProjectTaskUpdated` subscription.
pub const PROJECT_TASK_UPDATED: &str = concat!(
    "subscription ProjectTaskUpdated($workspaceId: ID!, $requestId: String!) {
  projectTaskUpdated(workspaceId: $workspaceId, requestId: $requestId) {
    ...ProjectTaskFragment
  }
}
",
    project_task_fragment!(),
    task_fragment!()
);

/// The `ProjectTaskDeleted` subscription.
pub const PROJECT_TASK_DELETED: &str =
    "subscription ProjectTaskDeleted($workspaceId: ID!, $requestId: String!) {
  projectTaskDeleted(workspaceId: $workspaceId, requestId: $requestId) {
    id
  }
}";

/// `taskFileUpdated(id:)` (one per attachment of the open task).
pub const TASK_FILE_UPDATED: &str = concat!(
    "subscription TaskFileUpdated($id: ID!, $requestId: String!) {
  taskFileUpdated(id: $id, requestId: $requestId) {
    ...TaskFileFragment
  }
}
",
    task_file_fragment!(),
    file_type_fragment!()
);
