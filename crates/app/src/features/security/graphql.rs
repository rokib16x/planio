//! GraphQL documents of the security area.

pub const SSO_PROVIDERS: &str = "{ ssoProviders { id displayName startPath } }";

pub const MY_TWO_FACTOR: &str = "{ myTwoFactor { enabled enabledAt pending recoveryCodesRemaining trustedDevices requiredBy requiredGraceUntil } }";
pub const BEGIN_ENROLLMENT: &str =
    "mutation { beginTwoFactorEnrollment { secret otpauthUrl qrSvg } }";
pub const CONFIRM_ENROLLMENT: &str =
    "mutation($code: String!) { confirmTwoFactorEnrollment(code: $code) { codes } }";
pub const DISABLE_TWO_FACTOR: &str =
    "mutation($input: DisableTwoFactorInput!) { disableTwoFactor(input: $input) }";
pub const REGENERATE_CODES: &str =
    "mutation($code: String!) { regenerateRecoveryCodes(code: $code) { codes } }";
pub const FORGET_DEVICES: &str = "mutation { forgetTrustedDevices }";

pub const MY_IDENTITIES: &str = "{ mySsoIdentities { id provider email createdAt lastLoginAt } ssoProviders { id displayName startPath } myAccountHasPassword me { email } }";
pub const UNLINK_IDENTITY: &str = "mutation($id: ID!) { unlinkSsoIdentity(id: $id) }";
pub const CHANGE_EMAIL: &str =
    "mutation($input: ChangeMyEmailInput!) { changeMyEmail(input: $input) }";

pub const MY_EXPORTS: &str = "{ myDataExports { id kind status progress sizeBytes error createdAt finishedAt expiresAt downloadPath } }";
pub const REQUEST_PERSONAL_EXPORT: &str = "mutation { requestPersonalExport { id } }";
pub const WORKSPACE_EXPORTS: &str = "query($ws: ID!) { workspaceExports(workspaceId: $ws) { id kind status progress sizeBytes error createdAt finishedAt expiresAt downloadPath } }";
pub const REQUEST_WORKSPACE_EXPORT: &str =
    "mutation($ws: ID!) { requestWorkspaceExport(workspaceId: $ws) { id } }";

pub const MY_ACTIVITY: &str = "query($before: String) { mySecurityActivity(first: 20, before: $before) { events { id action actorEmail ip userAgent metadata createdAt } nextCursor } }";
pub const AUDIT_EVENTS: &str = "query($ws: ID!, $f: AuditEventFilter, $before: String) { auditEvents(workspaceId: $ws, filter: $f, first: 50, before: $before) { events { id action actorId actorEmail targetType targetId ip userAgent metadata createdAt } nextCursor } }";
pub const AUDIT_CSV: &str =
    "query($ws: ID!, $f: AuditEventFilter) { auditEventsCsv(workspaceId: $ws, filter: $f) }";

pub const POLICY: &str = "query($ws: ID!) { workspaceSecurityPolicy(workspaceId: $ws) { requireTwoFactor twoFactorGraceDays ssoDomains } ssoProviders { id } }";
pub const UPDATE_POLICY: &str = "mutation($input: UpdateWorkspaceSecurityPolicyInput!) { updateWorkspaceSecurityPolicy(input: $input) { requireTwoFactor twoFactorGraceDays ssoDomains } }";

pub const GUESTS: &str = "query($ws: ID!) { workspaceGuests(workspaceId: $ws) { teammateId name email joinedAt expiresAt projectCount } }";
pub const SET_GUEST_EXPIRY: &str = "mutation($ws: ID!, $t: ID!, $at: Time) { setGuestAccessExpiry(workspaceId: $ws, teammateId: $t, expiresAt: $at) }";
