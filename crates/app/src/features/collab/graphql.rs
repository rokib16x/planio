//! GraphQL documents of the collab area (API: `planio_api::domains::collab`).

// ----- Admin ---------------------------------------------------------------

pub const MEMBER_FIELDS: &str = "id workspaceId teammateId name email image role joinedAt";

pub const WORKSPACE_MEMBERS: &str = "query WorkspaceMembers($workspaceId: ID!) {
  workspaceMembers(workspaceId: $workspaceId) { id workspaceId teammateId name email image role joinedAt }
}";

pub const MY_WORKSPACE_ROLE: &str =
    "query MyWorkspaceRole($workspaceId: ID!) { myWorkspaceRole(workspaceId: $workspaceId) }";

pub const WORKSPACE_INVITES: &str = "query WorkspaceInvites($workspaceId: ID!) {
  workspaceInvites(workspaceId: $workspaceId) { id workspaceId email role invitedBy status createdAt expiresAt }
}";

pub const WORKSPACE_USAGE: &str = "query WorkspaceUsage($workspaceId: ID!) {
  workspaceUsage(workspaceId: $workspaceId) {
    owners admins members guests pendingInvites projects tasks completedTasks overdueTasks
    portfolios goals messages savedSearches createdAt
  }
}";

pub const DELETED_WORKSPACES: &str =
    "query DeletedWorkspaces { deletedWorkspaces { id name deletedBy deletedAt restoreUntil } }";

pub const INVITE_PREVIEW: &str = "query InvitePreview($token: String!) {
  invitePreview(token: $token) { workspaceId workspaceName invitedByName email role status expiresAt }
}";

pub const CREATE_INVITE: &str =
    "mutation CreateWorkspaceInvite($input: CreateWorkspaceInviteInput!) {
  createWorkspaceInvite(input: $input) {
    token path emailSent
    invite { id workspaceId email role invitedBy status createdAt expiresAt }
  }
}";

pub const REVOKE_INVITE: &str =
    "mutation RevokeWorkspaceInvite($input: RevokeWorkspaceInviteInput!) {
  revokeWorkspaceInvite(input: $input) { id status }
}";

pub const ACCEPT_INVITE: &str =
    "mutation AcceptWorkspaceInvite($input: AcceptWorkspaceInviteInput!) {
  acceptWorkspaceInvite(input: $input) { id name }
}";

pub const SET_ROLE: &str = "mutation SetWorkspaceMemberRole($input: SetWorkspaceMemberRoleInput!) {
  setWorkspaceMemberRole(input: $input) { id workspaceId teammateId name email image role joinedAt }
}";

pub const REMOVE_MEMBER: &str =
    "mutation RemoveWorkspaceMember($input: RemoveWorkspaceMemberInput!) {
  removeWorkspaceMember(input: $input) { teammateId reassignedTaskIds unassignedTaskIds }
}";

pub const LEAVE_WORKSPACE: &str = "mutation LeaveWorkspace($input: LeaveWorkspaceInput!) {
  leaveWorkspace(input: $input) { teammateId }
}";

pub const CREATE_WORKSPACE: &str = "mutation CreateWorkspace($input: CreateWorkspaceInput!) {
  createWorkspace(input: $input) { id name }
}";

pub const RENAME_WORKSPACE: &str = "mutation RenameWorkspace($input: UpdateWorkspaceInput!) {
  updateWorkspace(input: $input) { id name description createdBy createdAt updatedAt }
}";

pub const DELETE_WORKSPACE: &str = "mutation DeleteWorkspace($input: DeleteWorkspaceInput!) {
  deleteWorkspace(input: $input) { id name restoreUntil }
}";

pub const RESTORE_WORKSPACE: &str = "mutation RestoreWorkspace($input: RestoreWorkspaceInput!) {
  restoreWorkspace(input: $input) { id name }
}";

pub const MEMBERS_CHANGED: &str =
    "subscription WorkspaceMembersChanged($workspaceId: ID!, $requestId: String!) {
  workspaceMembersChanged(workspaceId: $workspaceId, requestId: $requestId) {
    workspaceId teammateId kind
    member { id workspaceId teammateId name email image role joinedAt }
  }
}";

pub const MY_MEMBERSHIP_CHANGED: &str = "subscription MyMembershipChanged($requestId: String!) {
  myMembershipChanged(requestId: $requestId) { workspaceId teammateId kind }
}";

// ----- Portfolios ------------------------------------------------------------

macro_rules! portfolio_fields {
    () => {
        "id workspaceId name description color ownerId dueDate createdBy createdAt updatedAt status progress memberIds
  projects { projectId name dueDate ownerId totalTasks completedTasks overdueTasks status progress }"
    };
}

pub const PORTFOLIOS: &str = concat!(
    "query Portfolios($workspaceId: ID!) { portfolios(workspaceId: $workspaceId) { ",
    portfolio_fields!(),
    " } }"
);

pub const PORTFOLIO: &str = concat!(
    "query Portfolio($id: ID!) { portfolio(id: $id) { ",
    portfolio_fields!(),
    " } }"
);

pub const CREATE_PORTFOLIO: &str = concat!(
    "mutation CreatePortfolio($input: CreatePortfolioInput!) { createPortfolio(input: $input) { ",
    portfolio_fields!(),
    " } }"
);

pub const UPDATE_PORTFOLIO: &str = concat!(
    "mutation UpdatePortfolio($input: UpdatePortfolioInput!) { updatePortfolio(input: $input) { ",
    portfolio_fields!(),
    " } }"
);

pub const DELETE_PORTFOLIO: &str =
    "mutation DeletePortfolio($input: DeletePortfolioInput!) { deletePortfolio(input: $input) }";

pub const ADD_PORTFOLIO_PROJECT: &str = concat!(
    "mutation AddPortfolioProject($input: PortfolioProjectInput!) { addPortfolioProject(input: $input) { ",
    portfolio_fields!(),
    " } }"
);

pub const REMOVE_PORTFOLIO_PROJECT: &str = concat!(
    "mutation RemovePortfolioProject($input: PortfolioProjectInput!) { removePortfolioProject(input: $input) { ",
    portfolio_fields!(),
    " } }"
);

pub const ADD_PORTFOLIO_MEMBER: &str = concat!(
    "mutation AddPortfolioMember($input: PortfolioMemberInput!) { addPortfolioMember(input: $input) { ",
    portfolio_fields!(),
    " } }"
);

pub const REMOVE_PORTFOLIO_MEMBER: &str = concat!(
    "mutation RemovePortfolioMember($input: PortfolioMemberInput!) { removePortfolioMember(input: $input) { ",
    portfolio_fields!(),
    " } }"
);

pub const PORTFOLIO_CHANGED: &str = concat!(
    "subscription PortfolioChanged($workspaceId: ID!, $requestId: String!) { portfolioChanged(workspaceId: $workspaceId, requestId: $requestId) { id deleted portfolio { ",
    portfolio_fields!(),
    " } } }"
);

// ----- Goals -------------------------------------------------------------------

macro_rules! goal_fields {
    () => {
        "id workspaceId parentGoalId name description ownerId timePeriod dueDate status progressSource manualProgress progress
  subGoalIds createdBy createdAt updatedAt
  projects { projectId name dueDate ownerId totalTasks completedTasks overdueTasks status progress }
  tasks { taskId name completed dueDate assigneeId }"
    };
}

pub const GOALS: &str = concat!(
    "query Goals($workspaceId: ID!) { goals(workspaceId: $workspaceId) { ",
    goal_fields!(),
    " } }"
);

pub const GOAL_UPDATES: &str = "query GoalUpdates($goalId: ID!) {
  goalUpdates(goalId: $goalId) { id goalId teammateId status body createdAt }
}";

pub const CREATE_GOAL: &str = concat!(
    "mutation CreateGoal($input: CreateGoalInput!) { createGoal(input: $input) { ",
    goal_fields!(),
    " } }"
);

pub const UPDATE_GOAL: &str = concat!(
    "mutation UpdateGoal($input: UpdateGoalInput!) { updateGoal(input: $input) { ",
    goal_fields!(),
    " } }"
);

pub const DELETE_GOAL: &str =
    "mutation DeleteGoal($input: DeleteGoalInput!) { deleteGoal(input: $input) }";

pub const LINK_GOAL: &str = concat!(
    "mutation LinkGoal($input: GoalLinkInput!) { linkGoal(input: $input) { ",
    goal_fields!(),
    " } }"
);

pub const UNLINK_GOAL: &str = concat!(
    "mutation UnlinkGoal($input: GoalLinkInput!) { unlinkGoal(input: $input) { ",
    goal_fields!(),
    " } }"
);

pub const CREATE_GOAL_UPDATE: &str = "mutation CreateGoalUpdate($input: CreateGoalUpdateInput!) {
  createGoalUpdate(input: $input) { id goalId teammateId status body createdAt }
}";

pub const DELETE_GOAL_UPDATE: &str =
    "mutation DeleteGoalUpdate($input: DeleteGoalUpdateInput!) { deleteGoalUpdate(input: $input) }";

pub const GOAL_CHANGED: &str = concat!(
    "subscription GoalChanged($workspaceId: ID!, $requestId: String!) { goalChanged(workspaceId: $workspaceId, requestId: $requestId) { id deleted updatesChanged goal { ",
    goal_fields!(),
    " } } }"
);

// ----- Search ------------------------------------------------------------------

/// Task fields the search results and the calendar render (normalized into
/// the shared `EntityState` stores).
macro_rules! search_task_fields {
    () => {
        "id name description assigneeId completed completedAt dueDate dueTime createdBy createdAt updatedAt
  taskPriorityId taskParentId isNew
  projectTasks { id taskId projectId projectTaskSectionId createdAt updatedAt }
  taskLikes { id taskId teammateId workspaceId createdAt updatedAt }
  taskFeeds { id taskId teammateId description isPinned isFirst createdAt updatedAt }
  taskTags { id tagId taskId createdAt updatedAt }"
    };
}

pub const SEARCH_TASKS: &str = concat!(
    "query SearchTasks($workspaceId: ID!, $filter: TaskSearchInput, $limit: Int) { searchTasks(workspaceId: $workspaceId, filter: $filter, limit: $limit) { ",
    search_task_fields!(),
    " } }"
);

pub const CALENDAR_TASKS: &str = concat!(
    "query WorkspaceCalendarTasks($workspaceId: ID!, $from: Time!, $to: Time!) { workspaceCalendarTasks(workspaceId: $workspaceId, from: $from, to: $to) { ",
    search_task_fields!(),
    " } }"
);

pub const SEARCH_LOOKUPS: &str = "query SearchLookups($workspaceId: ID!) {
  workspaceTags(workspaceId: $workspaceId) { id name colorId workspaceId createdAt updatedAt }
}";

pub const PROJECT_SECTIONS: &str = "query ProjectSections($where: ProjectTaskSectionWhereInput) {
  projectTaskSections(where: $where) { edges { node { id name projectId } } }
}";

pub const SAVED_SEARCHES: &str = "query SavedSearches($workspaceId: ID!) {
  savedSearches(workspaceId: $workspaceId) { id workspaceId teammateId name filters createdAt updatedAt }
}";

pub const CREATE_SAVED_SEARCH: &str =
    "mutation CreateSavedSearch($input: CreateSavedSearchInput!) {
  createSavedSearch(input: $input) { id workspaceId teammateId name filters createdAt updatedAt }
}";

pub const UPDATE_SAVED_SEARCH: &str =
    "mutation UpdateSavedSearch($input: UpdateSavedSearchInput!) {
  updateSavedSearch(input: $input) { id workspaceId teammateId name filters createdAt updatedAt }
}";

pub const DELETE_SAVED_SEARCH: &str = "mutation DeleteSavedSearch($input: DeleteSavedSearchInput!) { deleteSavedSearch(input: $input) }";

pub const SAVED_SEARCH_CHANGED: &str =
    "subscription SavedSearchChanged($workspaceId: ID!, $requestId: String!) {
  savedSearchChanged(workspaceId: $workspaceId, requestId: $requestId) {
    id deleted savedSearch { id workspaceId teammateId name filters createdAt updatedAt }
  }
}";

/// Any task change in the workspace (search results and the calendar refetch).
pub const TASK_UPDATED_IDS: &str =
    "subscription CollabTaskUpdated($workspaceId: ID!, $requestId: String!) {
  taskUpdated(workspaceId: $workspaceId, requestId: $requestId) { id }
}";
pub const TASK_DELETED_IDS: &str =
    "subscription CollabTaskDeleted($workspaceId: ID!, $requestId: String!) {
  taskDeleted(workspaceId: $workspaceId, requestId: $requestId) { __typename }
}";
pub const TASK_UNDELETED_IDS: &str =
    "subscription CollabTaskUndeleted($workspaceId: ID!, $requestId: String!) {
  taskUndeleted(workspaceId: $workspaceId, requestId: $requestId) { __typename }
}";
pub const TASK_ASSIGNED_IDS: &str =
    "subscription CollabTaskAssigned($workspaceId: ID!, $requestId: String!) {
  taskAssigned(workspaceId: $workspaceId, requestId: $requestId) { __typename }
}";
pub const PROJECT_TASK_CREATED_IDS: &str =
    "subscription CollabProjectTaskCreated($workspaceId: ID!, $requestId: String!) {
  projectTaskCreated(workspaceId: $workspaceId, requestId: $requestId) { id }
}";

// ----- Messages ----------------------------------------------------------------

macro_rules! message_fields {
    () => {
        "id workspaceId parentId title body authorId edited likeTeammateIds replyCount lastActivityAt mentionIds createdAt updatedAt"
    };
}

pub const WORKSPACE_MESSAGES: &str = concat!(
    "query WorkspaceMessages($workspaceId: ID!) { workspaceMessages(workspaceId: $workspaceId) { ",
    message_fields!(),
    " } }"
);

pub const MESSAGE_THREAD: &str = concat!(
    "query WorkspaceMessageThread($id: ID!) { workspaceMessageThread(id: $id) { thread { ",
    message_fields!(),
    " } replies { ",
    message_fields!(),
    " } } }"
);

pub const CREATE_MESSAGE: &str = concat!(
    "mutation CreateWorkspaceMessage($input: CreateWorkspaceMessageInput!) { createWorkspaceMessage(input: $input) { ",
    message_fields!(),
    " } }"
);

pub const UPDATE_MESSAGE: &str = concat!(
    "mutation UpdateWorkspaceMessage($input: UpdateWorkspaceMessageInput!) { updateWorkspaceMessage(input: $input) { ",
    message_fields!(),
    " } }"
);

pub const DELETE_MESSAGE: &str = "mutation DeleteWorkspaceMessage($input: DeleteWorkspaceMessageInput!) { deleteWorkspaceMessage(input: $input) }";

pub const LIKE_MESSAGE: &str = concat!(
    "mutation LikeWorkspaceMessage($input: LikeWorkspaceMessageInput!) { likeWorkspaceMessage(input: $input) { ",
    message_fields!(),
    " } }"
);

pub const MESSAGE_CHANGED: &str = concat!(
    "subscription WorkspaceMessageChanged($workspaceId: ID!, $requestId: String!) { workspaceMessageChanged(workspaceId: $workspaceId, requestId: $requestId) { id threadId deleted message { ",
    message_fields!(),
    " } } }"
);

// ----- Inbox -------------------------------------------------------------------

pub const READ_ACTIVITY_IDS: &str =
    "query ReadActivityIds($workspaceId: ID!) { readActivityIds(workspaceId: $workspaceId) }";

pub const MARK_ACTIVITIES_READ: &str = "mutation MarkActivitiesRead($input: MarkActivitiesReadInput!) { markActivitiesRead(input: $input) }";

pub const ARCHIVE_ALL_ACTIVITIES: &str = "mutation ArchiveAllActivities($input: ArchiveAllActivitiesInput!) { archiveAllActivities(input: $input) }";
