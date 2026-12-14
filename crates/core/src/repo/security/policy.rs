//! Workspace security policies (admins).
//!
//! - **Require 2FA**: members without two-factor authentication are sent to
//!   the setup step at their next log-in. Until `two_factor_grace_days` after
//!   the policy was turned on (or after they joined, whichever is later) they
//!   may skip it; afterwards they must enroll to sign in, and session refresh
//!   is refused (so existing sessions end within 15 minutes).
//! - **Require SSO for domains**: members whose email is in one of the
//!   workspace's `sso_domains` can't log in with a password (SSO only; API
//!   tokens keep working). An admin can only list domains of their own
//!   email address, so a workspace can't lock out unrelated accounts.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    db::Db,
    repo::collab::roles::{Role, require_role},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    pub workspace_id: String,
    pub require_two_factor: bool,
    pub two_factor_required_since: Option<DateTime<Utc>>,
    pub two_factor_grace_days: i32,
    pub sso_domains: Vec<String>,
    pub updated_by: Option<String>,
    pub updated_at: DateTime<Utc>,
}

impl Policy {
    fn default_for(workspace_id: &str) -> Self {
        Self {
            workspace_id: workspace_id.to_owned(),
            require_two_factor: false,
            two_factor_required_since: None,
            two_factor_grace_days: 7,
            sso_domains: vec![],
            updated_by: None,
            updated_at: Utc::now(),
        }
    }
}

/// The workspace's policy (members may read it).
pub async fn get(db: &Db, viewer: &str, workspace_id: &str) -> Result<Policy> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    load(db, workspace_id).await
}

async fn load(db: &Db, workspace_id: &str) -> Result<Policy> {
    let row: Option<Policy> =
        sqlx::query_as("SELECT * FROM workspace_security_policies WHERE workspace_id = $1")
            .bind(workspace_id)
            .fetch_optional(db)
            .await?;
    Ok(row.unwrap_or_else(|| Policy::default_for(workspace_id)))
}

#[derive(Debug, Clone, Default)]
pub struct PolicyInput {
    pub require_two_factor: Option<bool>,
    pub two_factor_grace_days: Option<i32>,
    pub sso_domains: Option<Vec<String>>,
}

fn normalize_domain(d: &str) -> Result<String> {
    let d = d.trim().trim_start_matches('@').to_ascii_lowercase();
    let ok = d.contains('.')
        && !d.starts_with('.')
        && !d.ends_with('.')
        && d.len() <= 253
        && d.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if ok {
        Ok(d)
    } else {
        Err(Error::Invalid(format!("{d:?} is not a domain")))
    }
}

pub fn email_domain(email: &str) -> Option<String> {
    email
        .rsplit_once('@')
        .map(|(_, d)| d.trim().to_ascii_lowercase())
}

/// Change the policy (admins). Returns `(before, after)` for the audit log.
pub async fn update(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    input: PolicyInput,
) -> Result<(Policy, Policy)> {
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    let before = load(db, workspace_id).await?;
    let mut next = before.clone();
    if let Some(on) = input.require_two_factor {
        if on && !before.require_two_factor {
            next.two_factor_required_since = Some(Utc::now());
        }
        if !on {
            next.two_factor_required_since = None;
        }
        next.require_two_factor = on;
    }
    if let Some(days) = input.two_factor_grace_days {
        if !(0..=90).contains(&days) {
            return Err(Error::Invalid("the grace period is 0 to 90 days".into()));
        }
        next.two_factor_grace_days = days;
    }
    if let Some(domains) = input.sso_domains {
        let mut list = domains
            .iter()
            .filter(|d| !d.trim().is_empty())
            .map(|d| normalize_domain(d))
            .collect::<Result<Vec<_>>>()?;
        list.sort();
        list.dedup();
        let own_email: String = sqlx::query_scalar("SELECT email FROM teammates WHERE id = $1")
            .bind(viewer)
            .fetch_one(db)
            .await?;
        let own = email_domain(&own_email).unwrap_or_default();
        if let Some(bad) = list
            .iter()
            .find(|d| !before.sso_domains.contains(d) && **d != own)
        {
            return Err(Error::Invalid(format!(
                "you can only require SSO for your own email domain ({own}), not {bad}"
            )));
        }
        if !list.is_empty() && super::sso::SsoConfig::global().providers.is_empty() {
            return Err(Error::Invalid(
                "no single sign-on provider is configured on this server".into(),
            ));
        }
        next.sso_domains = list;
    }
    let saved: Policy = sqlx::query_as(
        r#"INSERT INTO workspace_security_policies
             (workspace_id, require_two_factor, two_factor_required_since, two_factor_grace_days, sso_domains, updated_by, updated_at)
           VALUES ($1, $2, $3, $4, $5, $6, now())
           ON CONFLICT (workspace_id) DO UPDATE SET
             require_two_factor = EXCLUDED.require_two_factor,
             two_factor_required_since = EXCLUDED.two_factor_required_since,
             two_factor_grace_days = EXCLUDED.two_factor_grace_days,
             sso_domains = EXCLUDED.sso_domains,
             updated_by = EXCLUDED.updated_by,
             updated_at = now()
           RETURNING *"#,
    )
    .bind(workspace_id)
    .bind(next.require_two_factor)
    .bind(next.two_factor_required_since)
    .bind(next.two_factor_grace_days)
    .bind(&next.sso_domains)
    .bind(viewer)
    .fetch_one(db)
    .await?;
    Ok((before, saved))
}

/// A 2FA requirement the teammate hasn't met yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoFactorRequirement {
    /// Names of the workspaces that require it.
    pub workspaces: Vec<String>,
    /// Until when the setup can be skipped.
    pub grace_until: DateTime<Utc>,
}

impl TwoFactorRequirement {
    pub fn can_skip(&self) -> bool {
        Utc::now() < self.grace_until
    }
}

/// `Some` when a workspace of the teammate requires 2FA and it is off.
pub async fn two_factor_requirement(
    db: &Db,
    teammate_id: &str,
) -> Result<Option<TwoFactorRequirement>> {
    if super::two_factor::is_enabled(db, teammate_id).await? {
        return Ok(None);
    }
    let rows: Vec<(String, DateTime<Utc>, i32)> = sqlx::query_as(
        r#"SELECT w.name, greatest(coalesce(p.two_factor_required_since, p.updated_at), wt.created_at),
                  p.two_factor_grace_days
             FROM workspace_security_policies p
             JOIN workspace_teammates wt ON wt.workspace_id = p.workspace_id AND wt.teammate_id = $1
             JOIN workspaces w ON w.id = p.workspace_id
            WHERE p.require_two_factor
            ORDER BY w.name"#,
    )
    .bind(teammate_id)
    .fetch_all(db)
    .await?;
    let Some(grace_until) = rows
        .iter()
        .map(|(_, since, days)| *since + Duration::days(i64::from(*days)))
        .min()
    else {
        return Ok(None);
    };
    Ok(Some(TwoFactorRequirement {
        workspaces: rows.into_iter().map(|r| r.0).collect(),
        grace_until,
    }))
}

/// May the teammate's session be refreshed? Not when a required 2FA setup
/// is overdue.
pub async fn refresh_allowed(db: &Db, teammate_id: &str) -> Result<bool> {
    Ok(two_factor_requirement(db, teammate_id)
        .await?
        .is_none_or(|r| r.can_skip()))
}

/// Names of the workspaces that require SSO for this teammate's email
/// domain (empty when password log-in is fine).
pub async fn sso_required(db: &Db, teammate_id: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        r#"SELECT w.name FROM workspace_security_policies p
             JOIN workspace_teammates wt ON wt.workspace_id = p.workspace_id AND wt.teammate_id = $1
             JOIN workspaces w ON w.id = p.workspace_id
             JOIN teammates t ON t.id = $1
            WHERE lower(split_part(t.email, '@', 2)) = ANY(p.sso_domains)
            ORDER BY w.name"#,
    )
    .bind(teammate_id)
    .fetch_all(db)
    .await?)
}
