//! The audit log: append-only `audit_events` (a trigger refuses updates and
//! deletes except from [`purge`]).
//!
//! Events are recorded by the auth routes (log-ins, failures, 2FA, SSO), by
//! the GraphQL audit extension for security-relevant mutations of every
//! domain (`api::domains::security::audit`), and by the security domain
//! itself (policies, exports). Workspace admins read their workspace's events
//! ([`list`], [`csv`]); everybody sees their own security activity
//! ([`mine`]). Events are kept for `AUDIT_RETENTION_DAYS` (default 365).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{new_id, prefix};
use crate::{
    Result,
    db::Db,
    repo::collab::roles::{Role, require_role},
};

/// Action names (stable; the admin UI filters by them).
pub mod action {
    pub const LOGIN: &str = "auth.login";
    pub const LOGIN_FAILED: &str = "auth.login_failed";
    pub const LOGOUT: &str = "auth.logout";
    pub const SIGNUP: &str = "auth.signup";
    pub const TWO_FACTOR_CHALLENGE_FAILED: &str = "auth.two_factor_failed";
    pub const TWO_FACTOR_ENABLED: &str = "two_factor.enabled";
    pub const TWO_FACTOR_DISABLED: &str = "two_factor.disabled";
    pub const RECOVERY_CODES_REGENERATED: &str = "two_factor.recovery_codes_regenerated";
    pub const RECOVERY_CODE_USED: &str = "two_factor.recovery_code_used";
    pub const TRUSTED_DEVICES_FORGOTTEN: &str = "two_factor.devices_forgotten";
    pub const SSO_LOGIN: &str = "sso.login";
    pub const SSO_LOGIN_FAILED: &str = "sso.login_failed";
    pub const SSO_LINKED: &str = "sso.linked";
    pub const SSO_UNLINKED: &str = "sso.unlinked";
    pub const EMAIL_CHANGED: &str = "account.email_changed";
    pub const SESSIONS_REVOKED: &str = "session.revoked_all";
    pub const POLICY_CHANGED: &str = "workspace.security_policy_changed";
    pub const EXPORT_REQUESTED: &str = "export.requested";
    pub const EXPORT_DOWNLOADED: &str = "export.downloaded";
    pub const GUEST_EXPIRY_SET: &str = "guest.expiry_set";
    pub const GUEST_EXPIRED: &str = "guest.expired";
}

/// Who did it, from where.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AuditContext {
    pub actor_id: Option<String>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
}

impl AuditContext {
    pub fn actor(actor_id: &str) -> Self {
        Self {
            actor_id: Some(actor_id.to_owned()),
            ..Default::default()
        }
    }
    pub fn with_actor(&self, actor_id: &str) -> Self {
        Self {
            actor_id: Some(actor_id.to_owned()),
            ..self.clone()
        }
    }
}

/// What happened.
#[derive(Debug, Clone, Default)]
pub struct NewEvent {
    pub action: String,
    pub workspace_id: Option<String>,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub metadata: Value,
}

impl NewEvent {
    pub fn new(action: &str) -> Self {
        Self {
            action: action.to_owned(),
            metadata: Value::Object(Default::default()),
            ..Default::default()
        }
    }
    pub fn workspace(mut self, id: impl Into<String>) -> Self {
        self.workspace_id = Some(id.into());
        self
    }
    pub fn target(mut self, kind: &str, id: impl Into<String>) -> Self {
        self.target_type = Some(kind.to_owned());
        self.target_id = Some(id.into());
        self
    }
    pub fn meta(mut self, metadata: Value) -> Self {
        self.metadata = metadata;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub id: String,
    pub workspace_id: Option<String>,
    pub actor_id: Option<String>,
    pub actor_email: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub metadata: Value,
    pub created_at: DateTime<Utc>,
}

fn clip(s: Option<&str>, max: usize) -> Option<String> {
    s.map(|s| s.chars().take(max).collect())
}

/// Append an event. The actor's email is snapshotted.
pub async fn record<'e>(
    db: impl sqlx::PgExecutor<'e>,
    ctx: &AuditContext,
    ev: NewEvent,
) -> Result<String> {
    let id = new_id(prefix::AUDIT_EVENT);
    sqlx::query(
        r#"INSERT INTO audit_events
             (id, workspace_id, actor_id, actor_email, action, target_type, target_id, ip, user_agent, metadata)
           VALUES ($1, $2, $3, (SELECT email FROM teammates WHERE id = $3), $4, $5, $6, $7, $8, $9)"#,
    )
    .bind(&id)
    .bind(&ev.workspace_id)
    .bind(&ctx.actor_id)
    .bind(&ev.action)
    .bind(&ev.target_type)
    .bind(&ev.target_id)
    .bind(clip(ctx.ip.as_deref(), 64))
    .bind(clip(ctx.user_agent.as_deref(), 512))
    .bind(&ev.metadata)
    .execute(db)
    .await?;
    Ok(id)
}

/// [`record`], logging (not returning) a failure: auditing must not break
/// the action it describes.
pub async fn record_quietly(db: &Db, ctx: &AuditContext, ev: NewEvent) {
    let action = ev.action.clone();
    if let Err(e) = record(db, ctx, ev).await {
        tracing::error!(error = %e, %action, "audit event not recorded");
    }
}

/// Filters for the admin view (all optional).
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub actor_id: Option<String>,
    /// Exact action, or a prefix ending in `.` (e.g. `auth.`).
    pub action: Option<String>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    /// Keyset pagination: events older than this id.
    pub before: Option<String>,
    pub limit: Option<i64>,
}

fn push_filters(qb: &mut sqlx::QueryBuilder<sqlx::Postgres>, f: &Filter) {
    if let Some(a) = &f.actor_id {
        qb.push(" AND actor_id = ").push_bind(a.clone());
    }
    if let Some(a) = f.action.as_deref().filter(|a| !a.is_empty()) {
        if a.ends_with('.') {
            qb.push(" AND starts_with(action, ")
                .push_bind(a.to_owned())
                .push(")");
        } else {
            qb.push(" AND action = ").push_bind(a.to_owned());
        }
    }
    if let Some(from) = f.from {
        qb.push(" AND created_at >= ").push_bind(from);
    }
    if let Some(to) = f.to {
        qb.push(" AND created_at < ").push_bind(to);
    }
    if let Some(before) = &f.before {
        qb.push(" AND id < ").push_bind(before.clone());
    }
}

/// A workspace's events, newest first (admins only). Ids are ULIDs, so id
/// order is time order.
pub async fn list(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    f: &Filter,
) -> Result<Vec<AuditEvent>> {
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    let mut qb = sqlx::QueryBuilder::new("SELECT * FROM audit_events WHERE workspace_id = ");
    qb.push_bind(workspace_id.to_owned());
    push_filters(&mut qb, f);
    qb.push(" ORDER BY id DESC LIMIT ")
        .push_bind(f.limit.unwrap_or(50).clamp(1, 10_000));
    Ok(qb.build_query_as().fetch_all(db).await?)
}

/// The viewer's own security activity: what they did, and events about
/// their account (e.g. failed log-ins), newest first.
pub async fn mine(db: &Db, viewer: &str, f: &Filter) -> Result<Vec<AuditEvent>> {
    let mut qb = sqlx::QueryBuilder::new("SELECT * FROM audit_events WHERE (actor_id = ");
    qb.push_bind(viewer.to_owned())
        .push(" OR (target_type = 'teammate' AND target_id = ")
        .push_bind(viewer.to_owned())
        .push(")) AND (starts_with(action, 'auth.') OR starts_with(action, 'two_factor.') OR starts_with(action, 'sso.') OR starts_with(action, 'session.') OR starts_with(action, 'account.') OR starts_with(action, 'api_token.') OR starts_with(action, 'oauth.') OR starts_with(action, 'export.'))");
    push_filters(&mut qb, f);
    qb.push(" ORDER BY id DESC LIMIT ")
        .push_bind(f.limit.unwrap_or(50).clamp(1, 500));
    Ok(qb.build_query_as().fetch_all(db).await?)
}

fn csv_field(s: &str) -> String {
    // Quote everything; neutralize spreadsheet formulas.
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s.to_owned()
    };
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// CSV of events (header + one line each).
pub fn to_csv(events: &[AuditEvent]) -> String {
    let mut out = String::from(
        "id,created_at,action,actor_id,actor_email,target_type,target_id,workspace_id,ip,user_agent,metadata\n",
    );
    for e in events {
        let cols = [
            e.id.clone(),
            e.created_at.to_rfc3339(),
            e.action.clone(),
            e.actor_id.clone().unwrap_or_default(),
            e.actor_email.clone().unwrap_or_default(),
            e.target_type.clone().unwrap_or_default(),
            e.target_id.clone().unwrap_or_default(),
            e.workspace_id.clone().unwrap_or_default(),
            e.ip.clone().unwrap_or_default(),
            e.user_agent.clone().unwrap_or_default(),
            e.metadata.to_string(),
        ];
        out.push_str(
            &cols
                .iter()
                .map(|c| csv_field(c))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }
    out
}

/// A workspace's events matching the filters as CSV (admins; at most 10 000).
pub async fn csv(db: &Db, viewer: &str, workspace_id: &str, f: &Filter) -> Result<String> {
    let f = Filter {
        limit: Some(10_000),
        before: None,
        ..f.clone()
    };
    Ok(to_csv(&list(db, viewer, workspace_id, &f).await?))
}

/// Retention in days (`AUDIT_RETENTION_DAYS`, default 365, at least 1).
pub fn retention_days() -> i32 {
    std::env::var("AUDIT_RETENTION_DAYS")
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|d| *d >= 1)
        .unwrap_or(365)
}

/// Delete events older than `days`. Runs under a transaction-scoped advisory
/// lock so only one server instance purges at a time (returns 0 when another
/// one holds it).
pub async fn purge(db: &Db, days: i32) -> Result<u64> {
    let mut tx = db.begin().await?;
    let locked: bool =
        sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(hashtext('planio.audit_purge'))")
            .fetch_one(&mut *tx)
            .await?;
    if !locked {
        return Ok(0);
    }
    sqlx::query("SELECT set_config('planio.audit_purge', 'on', true)")
        .execute(&mut *tx)
        .await?;
    let n = sqlx::query(
        "DELETE FROM audit_events WHERE created_at < now() - make_interval(days => $1)",
    )
    .bind(days)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_escapes() {
        assert_eq!(csv_field("a\"b"), "\"a\"\"b\"");
        assert_eq!(csv_field("=cmd()"), "\"'=cmd()\"");
    }
}
