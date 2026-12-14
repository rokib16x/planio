//! Project GraphQL documents.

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
  isPrivate
  archivedAt
  isTemplate
  defaultView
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

/// The `ProjectLightColors` query.
pub const PROJECT_LIGHT_COLORS: &str = concat!(
    "query ProjectLightColors(
  $after: Cursor
  $before: Cursor
  $first: Int
  $last: Int
  $where: ProjectLightColorWhereInput
) {
  projectLightColors(
    after: $after
    before: $before
    first: $first
    last: $last
    where: $where
  ) {
    edges {
      node {
        ...ProjectLightColorFragment
      }
    }
  }
}
fragment ProjectLightColorFragment on ProjectLightColor {
  id
  color {
    ...ColorFragment
  }
  createdAt
  updatedAt
}
",
    color_fragment!()
);

/// The `ProjectIcons` query.
pub const PROJECT_ICONS: &str = "query ProjectIcons(
  $after: Cursor
  $before: Cursor
  $first: Int
  $last: Int
  $where: ProjectIconWhereInput
) {
  projectIcons(
    after: $after
    before: $before
    first: $first
    last: $last
    where: $where
  ) {
    edges {
      node {
        ...ProjectIconFragment
      }
    }
  }
}
fragment ProjectIconFragment on ProjectIcon {
  id
  icon {
    ...IconFragment
  }
  createdAt
  updatedAt
}
fragment IconFragment on Icon {
  id
  name
  icon
  createdAt
  updatedAt
}
";

/// The `UpdateProject` mutation.
pub const UPDATE_PROJECT: &str = concat!(
    "mutation UpdateProject($input: UpdateProjectInput!) {
  updateProject(input: $input) {
    ...ProjectFragment
  }
}
",
    project_fragment!(),
    project_teammate_fragment!(),
    teammate_fragment!()
);

/// `createProject` (same selection as `updateProject`).
pub const CREATE_PROJECT: &str = concat!(
    "mutation CreateProject($input: CreateProjectInput!) {
  createProject(input: $input) {
    ...ProjectFragment
  }
}
",
    project_fragment!(),
    project_teammate_fragment!(),
    teammate_fragment!()
);

/// The `UpdateProjectTeammate` mutation.
pub const UPDATE_PROJECT_TEAMMATE: &str = concat!(
    "mutation UpdateProjectTeammate($input: UpdateProjectTeammateInput!) {
  updateProjectTeammate(input: $input) {
    ...ProjectTeammateFragment
  }
}
",
    project_teammate_fragment!(),
    teammate_fragment!()
);

/// `createProjectTeammate`.
pub const CREATE_PROJECT_TEAMMATE: &str = concat!(
    "mutation CreateProjectTeammate($input: CreateProjectTeammateInput!) {
  createProjectTeammate(input: $input) {
    ...ProjectTeammateFragment
  }
}
",
    project_teammate_fragment!(),
    teammate_fragment!()
);

/// The `UpdateProjectTeammateOwner` mutation.
pub const UPDATE_PROJECT_TEAMMATE_OWNER: &str = concat!(
    "mutation UpdateProjectTeammateOwner($input: UpdateProjectTeammateOwnerInput!) {
  updateProjectTeammateOwner(input: $input) {
    ...ProjectTeammateFragment
  }
}
",
    project_teammate_fragment!(),
    teammate_fragment!()
);

/// The `ProjectTeammateUpdated` subscription (keyed by project teammate id).
pub const PROJECT_TEAMMATE_UPDATED: &str = concat!(
    "subscription ProjectTeammateUpdated($id: ID!, $requestId: String!) {
  projectTeammateUpdated(id: $id, requestId: $requestId) {
    ...ProjectTeammateFragment
  }
}
",
    project_teammate_fragment!(),
    teammate_fragment!()
);

/// Resolve a project task (search results carry the project task id).
pub const PROJECT_TASK_BY_ID: &str = "query ProjectTaskById($id: ID!) {
  projectTask(where: { id: $id }) {
    id
    taskId
    projectId
  }
}
";
