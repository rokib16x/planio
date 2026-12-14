//! Settings GraphQL documents (`domains/preferences` in the API).

macro_rules! preferences_fields {
    () => {
        "schemaVersion
    theme
    accent
    density
    fontSize
    reduceMotion
    sidebarCollapsed
    hiddenSidebarSections
    landingPage
    defaultMyTasksView
    defaultProjectView
    defaultLayout {
      columns { kind disabled width order }
      sortCode
      completedCode
      savedAt
      appliedTo
    }
    weekStart
    dateFormat
    timeFormat
    inboxNotifications { assigned comments mentions likes dueSoon projectUpdates taskUpdates membership reminders }
    browserNotifications
    emailNotifications { assigned comments mentions likes dueSoon projectUpdates taskUpdates membership reminders }
    emailFrequency
    shortcutsEnabled"
    };
}

/// `myPreferences`.
pub const MY_PREFERENCES: &str = concat!(
    "query MyPreferences {\n  myPreferences {\n    ",
    preferences_fields!(),
    "\n  }\n}\n"
);

/// `updateMyPreferences` (partial).
pub const UPDATE_MY_PREFERENCES: &str = concat!(
    "mutation UpdateMyPreferences($input: UpdateMyPreferencesInput!) {\n  updateMyPreferences(input: $input) {\n    ",
    preferences_fields!(),
    "\n  }\n}\n"
);

/// `myPreferencesUpdated(requestId:)`: changes from the viewer's other tabs.
pub const MY_PREFERENCES_UPDATED: &str = concat!(
    "subscription MyPreferencesUpdated($requestId: String!) {\n  myPreferencesUpdated(requestId: $requestId) {\n    ",
    preferences_fields!(),
    "\n  }\n}\n"
);

pub const MY_SESSIONS: &str = "query MySessions {
  mySessions { id device userAgent createdAt lastUsedAt expiresAt current }
}
";

pub const MY_ACCOUNT_DELETION_BLOCKERS: &str = "query MyAccountDeletionBlockers {
  myAccountDeletionBlockers { workspaceId name otherMembers }
}
";

pub const CHANGE_MY_PASSWORD: &str = "mutation ChangeMyPassword($input: ChangeMyPasswordInput!) {
  changeMyPassword(input: $input) { revokedSessions }
}
";

pub const REVOKE_MY_SESSION: &str = "mutation RevokeMySession($id: ID!) {
  revokeMySession(id: $id)
}
";

pub const REVOKE_MY_OTHER_SESSIONS: &str = "mutation RevokeMyOtherSessions {
  revokeMyOtherSessions
}
";

pub const DELETE_MY_ACCOUNT: &str = "mutation DeleteMyAccount($input: DeleteMyAccountInput!) {
  deleteMyAccount(input: $input)
}
";
