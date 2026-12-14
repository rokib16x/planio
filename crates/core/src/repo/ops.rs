//! Operations: shared rate limits, background jobs that are safe with several
//! instances, retention purges and cleanup (migration `0012_ops.sql`).
//!
//! - [`rate_limit`]: sliding-window limits in Postgres, shared by every
//!   instance (log-in throttle, OAuth token endpoint, client registration).
//! - [`jobs`]: `run_exclusive` runs a job on one instance at a time (advisory
//!   lock) and at most once per interval (`ops_jobs`). Every periodic job uses it.
//! - [`purge`]: permanently deletes soft-deleted workspaces after their restore
//!   window, with everything that belongs to them and their stored media.
//! - [`cleanup`]: drops expired sessions, OAuth codes/tokens, invites, old
//!   rate-limit hits and relayed large events.

pub mod cleanup;
pub mod jobs;
pub mod purge;
pub mod rate_limit;

#[cfg(test)]
mod tests;
