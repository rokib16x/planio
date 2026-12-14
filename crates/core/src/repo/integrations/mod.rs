//! Integrations & productivity (migration `0015_integrations.sql`):
//!
//! - [`palette`]: the command palette's server search (tasks, projects,
//!   people, portfolios, goals, saved searches, docs) with the same privacy
//!   rules as every other read, and recent items;
//! - [`forms`]: intake forms (public or members-only links) whose
//!   submissions create tasks, with spam protection;
//! - [`webhooks`]: outgoing workspace webhooks fed from the event bus, signed
//!   with HMAC-SHA256, retried with exponential backoff, with a delivery log;
//! - [`importers`]: Trello / Jira / Asana / Monday CSV and Trello JSON imports
//!   as background jobs with idempotent re-runs;
//! - [`docs`]: rich-text project and workspace docs with version history.
//!
//! Event-bus topics raised here are listed in [`events`].

pub mod docs;
pub mod events;
pub mod forms;
pub mod importers;
pub mod palette;
mod taskgen;
pub mod webhooks;

use sha2::{Digest, Sha256};

use crate::{
    Error, Result,
    db::Db,
    repo::collab::roles::{Role, require_role},
};

/// Lower-case hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// `n` random bytes as hex.
pub(crate) fn random_hex(n: usize) -> Result<String> {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).map_err(|e| Error::Internal(format!("rng: {e}")))?;
    Ok(hex::encode(bytes))
}

/// A member (not a guest) of the project's workspace who may see and change
/// the project. Returns the workspace.
pub(crate) async fn project_member_writer(
    db: &Db,
    viewer: &str,
    project_id: &str,
) -> Result<String> {
    let ws = crate::repo::planning::project_write_access(db, viewer, project_id).await?;
    require_role(db, viewer, &ws, Role::Member).await?;
    Ok(ws)
}

/// Trim and cap a user-supplied string.
pub(crate) fn clip(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}
