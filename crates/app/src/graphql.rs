//! GraphQL documents shared by the app shell.
//!
//! Fragments are macros so documents can be assembled with `concat!` at compile
//! time. Add new documents next to the area that uses them, following this pattern.
//! (The typed client/codegen being prepared separately can replace these later.)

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

macro_rules! workspace_fragment {
    () => {
        "fragment WorkspaceFragment on Workspace {
  id
  name
  description
  createdBy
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

macro_rules! workspace_teammate_fragment {
    () => {
        "fragment WorkspaceTeammateFragment on WorkspaceTeammate {
  id
  isOwner
  role
  workspaceId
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

/// The `Me` query.
pub const ME: &str = "query Me {
  me {
    id
    email
    image
    name
    createdAt
    updatedAt
  }
}
";

/// Fallback while `me` is not implemented server-side: the teammate by id
/// (generated `teammates(where:)` connection).
pub const TEAMMATE_BY_ID: &str = concat!(
    "query TeammateById($id: ID!) {
  teammates(first: 1, where: { id: $id }) {
    edges {
      node {
        ...TeammateFragment
      }
    }
  }
}
",
    teammate_fragment!()
);

/// The `Workspace` query (workspaces are named after their owner, so the shell
/// filters by `createdBy`).
pub const WORKSPACE: &str = concat!(
    "query Workspace($where: WorkspaceWhereInput!) {
  workspace(where: $where) {
    ...WorkspaceFragment
  }
}
",
    workspace_fragment!()
);

/// The `Projects` query.
pub const PROJECTS: &str = concat!(
    "query Projects(
  $after: Cursor
  $before: Cursor
  $first: Int
  $last: Int
  $where: ProjectWhereInput
) {
  projects(
    after: $after
    before: $before
    first: $first
    last: $last
    where: $where
  ) {
    edges {
      node {
        ...ProjectFragment
      }
    }
  }
}
",
    project_fragment!(),
    project_teammate_fragment!(),
    teammate_fragment!()
);

/// The `ProjectBaseColors` query.
pub const PROJECT_BASE_COLORS: &str = concat!(
    "query ProjectBaseColors(
  $after: Cursor
  $before: Cursor
  $first: Int
  $last: Int
  $where: ProjectBaseColorWhereInput
) {
  projectBaseColors(
    after: $after
    before: $before
    first: $first
    last: $last
    where: $where
  ) {
    edges {
      node {
        ...ProjectBaseColorFragment
      }
    }
  }
}
fragment ProjectBaseColorFragment on ProjectBaseColor {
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

/// The `FavoriteProjectIds` query.
pub const FAVORITE_PROJECT_IDS: &str = "query FavoriteProjectIds($teammateId: ID!) {
  favoriteProjectIds(teammateId: $teammateId)
}
";

/// The `FavoriteWorkspaceIds` query.
pub const FAVORITE_WORKSPACE_IDS: &str =
    "query FavoriteWorkspaceIds($teammateId: ID!, $workspaceId: ID) {
  favoriteWorkspaceIds(teammateId: $teammateId, workspaceId: $workspaceId)
}
";

/// The `WorkspaceTeammates` query.
pub const WORKSPACE_TEAMMATES: &str = concat!(
    "query WorkspaceTeammates(
  $after: Cursor
  $before: Cursor
  $first: Int
  $last: Int
  $where: WorkspaceTeammateWhereInput
) {
  workspaceTeammates(
    after: $after
    before: $before
    first: $first
    last: $last
    where: $where
  ) {
    edges {
      node {
        ...WorkspaceTeammateFragment
      }
    }
  }
}
",
    workspace_teammate_fragment!(),
    teammate_fragment!()
);

/// The `WorkspaceUpdated` subscription.
pub const WORKSPACE_UPDATED: &str = concat!(
    "subscription WorkspaceUpdated($id: ID!, $requestId: String!) {
  workspaceUpdated(id: $id, requestId: $requestId) {
    ...WorkspaceFragment
  }
}
",
    workspace_fragment!()
);

/// The `ProjectUpdated` subscription.
pub const PROJECT_UPDATED: &str = concat!(
    "subscription ProjectUpdated($workspaceId: ID!, $requestId: String!) {
  projectUpdated(workspaceId: $workspaceId, requestId: $requestId) {
    ...ProjectFragment
  }
}
",
    project_fragment!(),
    project_teammate_fragment!(),
    teammate_fragment!()
);

/// The `FavoriteProjectIdsUpdated` subscription.
pub const FAVORITE_PROJECT_IDS_UPDATED: &str =
    "subscription FavoriteProjectIdsUpdated($teammateId: ID!, $requestId: String!) {
  favoriteProjectIdsUpdated(teammateId: $teammateId, requestId: $requestId)
}
";

macro_rules! favorite_project_fragment {
    () => {
        "fragment FavoriteProjectFragment on FavoriteProject {
  id
  projectId
  teammateId
  createdAt
  updatedAt
}
"
    };
}

/// The `CreateFavoriteProject` mutation.
pub const CREATE_FAVORITE_PROJECT: &str = concat!(
    "mutation CreateFavoriteProject($input: CreateFavoriteProjectInput!) {
  createFavoriteProject(input: $input) {
    ...FavoriteProjectFragment
  }
}
",
    favorite_project_fragment!()
);

/// The `DeleteFavoriteProject` mutation.
pub const DELETE_FAVORITE_PROJECT: &str = concat!(
    "mutation DeleteFavoriteProject($input: DeleteFavoriteProjectInput!) {
  deleteFavoriteProject(input: $input) {
    ...FavoriteProjectFragment
  }
}
",
    favorite_project_fragment!()
);
