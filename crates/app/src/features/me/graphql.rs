//! Me / favorites GraphQL documents.

macro_rules! teammate_fields {
    () => {
        "  id
    name
    image
    email
    createdAt
    updatedAt
"
    };
}

macro_rules! favorite_workspace_fragment {
    () => {
        "fragment FavoriteWorkspaceFragment on FavoriteWorkspace {
  id
  workspaceId
  teammateId
  createdAt
  updatedAt
}
"
    };
}

/// `updateMe`.
pub const UPDATE_ME: &str = concat!(
    "mutation UpdateMe($input: UpdateMeInput!) {
  updateMe(input: $input) {
  ",
    teammate_fields!(),
    "  }
}
"
);

/// `meUpdated(id:)`.
pub const ME_UPDATED: &str = concat!(
    "subscription MeUpdated($id: ID!) {
  meUpdated(id: $id) {
  ",
    teammate_fields!(),
    "  }
}
"
);

/// `teammateUpdated(id:, requestId:)`.
pub const TEAMMATE_UPDATED: &str = concat!(
    "subscription TeammateUpdated($id: ID!, $requestId: String!) {
  teammateUpdated(id: $id, requestId: $requestId) {
  ",
    teammate_fields!(),
    "  }
}
"
);

/// The `CreateFavoriteWorkspace` mutation.
pub const CREATE_FAVORITE_WORKSPACE: &str = concat!(
    "mutation CreateFavoriteWorkspace($input: CreateFavoriteWorkspaceInput!) {
  createFavoriteWorkspace(input: $input) {
    ...FavoriteWorkspaceFragment
  }
}
",
    favorite_workspace_fragment!()
);

/// The `DeleteFavoriteWorkspace` mutation.
pub const DELETE_FAVORITE_WORKSPACE: &str = concat!(
    "mutation DeleteFavoriteWorkspace($input: DeleteFavoriteWorkspaceInput!) {
  deleteFavoriteWorkspace(input: $input) {
    ...FavoriteWorkspaceFragment
  }
}
",
    favorite_workspace_fragment!()
);

/// The `FavoriteWorkspaceIdsUpdated` subscription.
pub const FAVORITE_WORKSPACE_IDS_UPDATED: &str = "subscription FavoriteWorkspaceIdsUpdated(
  $teammateId: ID!
  $requestId: String!
) {
  favoriteWorkspaceIdsUpdated(teammateId: $teammateId, requestId: $requestId)
}
";
