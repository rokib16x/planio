//! Workspace roles.
//!
//! | action                                              | Owner | Admin | Member | Guest |
//! |-----------------------------------------------------|:-----:|:-----:|:------:|:-----:|
//! | read workspace data, reply to / like messages       |   ✓   |   ✓   |   ✓    |   ✓   |
//! | comment on goals, own saved searches, leave         |   ✓   |   ✓   |   ✓    |   ✓   |
//! | create portfolios, goals, message threads           |   ✓   |   ✓   |   ✓    |       |
//! | edit / delete a portfolio or goal                   |   ✓   |   ✓   | owner/creator |  |
//! | rename the workspace                                |   ✓   |   ✓   |        |       |
//! | invite (Member / Guest / Admin), revoke invites     |   ✓   |   ✓   |        |       |
//! | change roles / remove members (not owners)          |   ✓   |   ✓   |        |       |
//! | make owners, change or remove owners                |   ✓   |       |        |       |
//! | delete / restore the workspace                      |   ✓   |       |        |       |
//!
//! The last owner can neither leave nor be demoted or removed.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// A workspace role, ordered by power (`Guest < Member < Admin < Owner`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Role {
    Guest,
    Member,
    Admin,
    Owner,
}

impl Role {
    /// The role of a `workspace_teammates` row: `is_owner` wins; an empty or
    /// unknown `role` reads as Member.
    pub fn from_row(role: &str, is_owner: bool) -> Self {
        if is_owner {
            return Role::Owner;
        }
        match role.trim().to_ascii_lowercase().as_str() {
            "admin" => Role::Admin,
            "guest" => Role::Guest,
            // An `Owner` role without `is_owner` is not an owner.
            _ => Role::Member,
        }
    }

    /// Parse a role name (case-insensitive).
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "owner" => Ok(Role::Owner),
            "admin" => Ok(Role::Admin),
            "member" => Ok(Role::Member),
            "guest" => Ok(Role::Guest),
            other => Err(Error::Invalid(format!("unknown role {other:?}"))),
        }
    }

    /// The stored name (`Owner`, `Admin`, `Member`, `Guest`).
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "Owner",
            Role::Admin => "Admin",
            Role::Member => "Member",
            Role::Guest => "Guest",
        }
    }

    pub fn is_admin(self) -> bool {
        self >= Role::Admin
    }
}

/// The teammate's role in the workspace, `None` if not a member.
pub async fn role_of<'e>(
    db: impl sqlx::PgExecutor<'e>,
    teammate_id: &str,
    workspace_id: &str,
) -> Result<Option<Role>> {
    let row: Option<(String, bool)> = sqlx::query_as(
        "SELECT role, is_owner FROM workspace_teammates WHERE teammate_id = $1 AND workspace_id = $2 LIMIT 1",
    )
    .bind(teammate_id)
    .bind(workspace_id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(r, o)| Role::from_row(&r, o)))
}

/// The teammate's role, or `Forbidden` if not a member or below `min`.
pub async fn require_role<'e>(
    db: impl sqlx::PgExecutor<'e>,
    teammate_id: &str,
    workspace_id: &str,
    min: Role,
) -> Result<Role> {
    match role_of(db, teammate_id, workspace_id).await? {
        Some(r) if r >= min => Ok(r),
        _ => Err(Error::Forbidden),
    }
}

/// Number of owners of the workspace.
pub async fn owner_count<'e>(db: impl sqlx::PgExecutor<'e>, workspace_id: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM workspace_teammates WHERE workspace_id = $1 AND is_owner",
    )
    .bind(workspace_id)
    .fetch_one(db)
    .await?)
}

/// May `actor` give `target_new` to a member whose role is `target_old`?
/// Admins manage non-owners up to Admin; only owners touch owners.
pub fn can_assign(actor: Role, target_old: Role, target_new: Role) -> bool {
    match actor {
        Role::Owner => true,
        Role::Admin => target_old != Role::Owner && target_new != Role::Owner,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing_and_order() {
        assert_eq!(Role::from_row("", true), Role::Owner);
        assert_eq!(Role::from_row("", false), Role::Member);
        assert_eq!(Role::from_row("Owner", false), Role::Member);
        assert_eq!(Role::from_row("admin", false), Role::Admin);
        assert_eq!(Role::from_row("Guest", false), Role::Guest);
        assert_eq!(Role::parse("ADMIN").unwrap(), Role::Admin);
        assert!(Role::parse("boss").is_err());
        assert!(Role::Guest < Role::Member && Role::Admin < Role::Owner);
        assert!(can_assign(Role::Owner, Role::Owner, Role::Member));
        assert!(can_assign(Role::Admin, Role::Member, Role::Admin));
        assert!(!can_assign(Role::Admin, Role::Owner, Role::Member));
        assert!(!can_assign(Role::Admin, Role::Member, Role::Owner));
        assert!(!can_assign(Role::Member, Role::Guest, Role::Member));
    }
}
