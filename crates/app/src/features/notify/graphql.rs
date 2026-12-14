//! Notification documents (Inbox, live events, reminders, mutes, history).

/// The task fields the Inbox puts into the shared stores.
macro_rules! task_fragments {
    () => {
        "fragment TaskFragment on Task {
  id
  name
  description
  assigneeId
  taskFeeds { id taskId teammateId description isPinned isFirst createdAt updatedAt }
  taskLikes { id taskId teammateId workspaceId createdAt updatedAt }
  projectTasks {
    id
    taskId
    projectId
    projectTaskSectionId
    project { id name projectBaseColorId projectLightColorId projectIconId createdBy createdAt updatedAt }
    createdAt
    updatedAt
  }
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
fragment NotificationFragment on Notification {
  id
  workspaceId
  kind
  category
  actorId
  actorIds
  taskId
  taskIds
  projectId
  taskFeedId
  messageId
  data
  count
  createdAt
  updatedAt
  readAt
  archivedAt
  isRead
  isArchived
  task { ...TaskFragment }
  tasks { ...TaskFragment }
}
"
    };
}

/// The Inbox (`archived: false`) or the Archive.
pub const NOTIFICATIONS: &str = concat!(
    "query Notifications($workspaceId: ID!, $archived: Boolean!) {
  notifications(workspaceId: $workspaceId, archived: $archived, first: 150) {
    ...NotificationFragment
  }
  notificationUnreadCount(workspaceId: $workspaceId)
}
",
    task_fragments!()
);

pub const UNREAD_COUNT: &str = "query NotificationUnreadCount($workspaceId: ID!) { notificationUnreadCount(workspaceId: $workspaceId) }";

pub const NOTIFICATION_EVENTS: &str = concat!(
    "subscription NotificationEvents($workspaceId: ID!, $requestId: String!) {
  notificationEvents(workspaceId: $workspaceId, requestId: $requestId) {
    action
    ids
    unreadCount
    notification { ...NotificationFragment }
  }
}
",
    task_fragments!()
);

pub const MARK_READ: &str = "mutation MarkNotificationsRead($input: MarkNotificationsReadInput!) { markNotificationsRead(input: $input) }";

pub const ARCHIVE: &str = "mutation ArchiveNotifications($input: ArchiveNotificationsInput!) { archiveNotifications(input: $input) }";

pub const MUTED: &str = "query NotificationMuted($targetId: ID!, $direct: Boolean!) { notificationMuted(targetId: $targetId, direct: $direct) }";

pub const MUTED_TARGETS: &str = "query MutedNotificationTargets { mutedNotificationTargets }";

pub const SET_MUTE: &str = "mutation SetNotificationMute($input: SetNotificationMuteInput!) { setNotificationMute(input: $input) }";

pub const REMINDERS: &str = "query MyTaskReminders($taskId: ID) { myTaskReminders(taskId: $taskId) { id taskId workspaceId remindAt note createdAt } }";

pub const CREATE_REMINDER: &str = "mutation CreateTaskReminder($input: CreateTaskReminderInput!) { createTaskReminder(input: $input) { id taskId workspaceId remindAt note createdAt } }";

pub const DELETE_REMINDER: &str = "mutation DeleteTaskReminder($input: DeleteTaskReminderInput!) { deleteTaskReminder(input: $input) }";

pub const TASK_HISTORY: &str = "query TaskHistory($taskId: ID!) { taskHistory(taskId: $taskId) { id taskId actorId field oldValue newValue createdAt updatedAt } }";

pub const TASK_HISTORY_CHANGED: &str =
    "subscription TaskHistoryChanged($taskId: ID!) { taskHistoryChanged(taskId: $taskId) }";

/// Every document, for the schema check in the tests.
#[cfg(test)]
pub const ALL: &[&str] = &[
    NOTIFICATIONS,
    UNREAD_COUNT,
    NOTIFICATION_EVENTS,
    MARK_READ,
    ARCHIVE,
    MUTED,
    MUTED_TARGETS,
    SET_MUTE,
    REMINDERS,
    CREATE_REMINDER,
    DELETE_REMINDER,
    TASK_HISTORY,
    TASK_HISTORY_CHANGED,
];
