//! Security and administration (migration `0016_security.sql`):
//!
//! - [`two_factor`]: TOTP (RFC 6238) enrollment and verification, one-time
//!   recovery codes, remembered devices and rate limiting of codes;
//! - [`policy`]: per-workspace policies (require 2FA with a grace period,
//!   require SSO for email domains);
//! - [`sso`]: OpenID Connect sign-in (Google, Microsoft, a generic issuer),
//!   ID token validation with cached JWKS, account linking;
//! - [`audit`]: the append-only audit log, its admin and personal views,
//!   CSV export and retention purge;
//! - [`exports`]: background workspace and personal data exports (ZIP);
//! - [`guests`]: guest access expiry;
//! - [`crypto`]: secret encryption at rest and random tokens.

pub mod audit;
pub mod crypto;
pub mod exports;
pub mod guests;
pub mod policy;
pub mod sso;
pub mod two_factor;

/// Id prefixes of the security tables.
pub mod prefix {
    pub const SSO_IDENTITY: &str = "0YA";
    pub const RECOVERY_CODE: &str = "0YB";
    pub const TRUSTED_DEVICE: &str = "0YC";
    pub const AUDIT_EVENT: &str = "0YD";
    pub const DATA_EXPORT: &str = "0YE";
}

pub(crate) fn new_id(prefix: &str) -> String {
    crate::id::new_id(prefix)
}

/// Does the teammate have a password (as opposed to an SSO-only account)?
pub async fn has_password(db: &crate::db::Db, teammate_id: &str) -> crate::Result<bool> {
    let hash: Option<Option<String>> =
        sqlx::query_scalar("SELECT password_hash FROM teammates WHERE id = $1")
            .bind(teammate_id)
            .fetch_optional(db)
            .await?;
    Ok(hash.flatten().is_some())
}

/// Check the teammate's password (`false` without one).
pub async fn check_password(
    db: &crate::db::Db,
    teammate_id: &str,
    password: &str,
) -> crate::Result<bool> {
    let hash: Option<Option<String>> =
        sqlx::query_scalar("SELECT password_hash FROM teammates WHERE id = $1")
            .bind(teammate_id)
            .fetch_optional(db)
            .await?;
    Ok(hash
        .flatten()
        .is_some_and(|h| crate::auth::verify_password(password, &h)))
}
