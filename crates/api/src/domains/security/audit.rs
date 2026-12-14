//! The audit log over GraphQL: the admin view (`auditEvents`, filters,
//! keyset pagination, CSV), the viewer's own security activity, and the
//! [`AuditLog`] schema extension.
//!
//! [`AuditLog`] records security-relevant operations of every domain
//! without touching their resolvers: after an operation runs, each root
//! field listed in [`RULES`] that succeeded (no error under its path) is
//! recorded with the viewer, IP and user agent, its arguments as metadata
//! (secrets such as passwords, codes and tokens removed), the target id and
//! the workspace (from the arguments, the selected result, or looked up from
//! the target). Domains that need richer events call
//! `planio_core::repo::security::audit::record` themselves.

use std::sync::{Arc, Mutex};

use async_graphql::{
    Context, ID, InputObject, Object, Response, ServerResult, SimpleObject, Variables,
    extensions::{Extension, ExtensionContext, ExtensionFactory, NextExecute, NextParseQuery},
    parser::types::{ExecutableDocument, OperationType, Selection},
};
use planio_core::repo::security::audit::{self as repo, AuditContext, Filter, NewEvent};
use serde_json::{Map, Value};

use super::RequestMeta;
use crate::{
    ApiState, Viewer,
    context::{CtxExt, GqlResult},
    scalars::Time,
};

// ---------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------

#[derive(SimpleObject)]
pub struct AuditEvent {
    pub id: ID,
    pub workspace_id: Option<ID>,
    pub actor_id: Option<ID>,
    /// The actor's email when the event was recorded.
    pub actor_email: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub metadata: async_graphql::Json<Value>,
    pub created_at: Time,
}

impl From<repo::AuditEvent> for AuditEvent {
    fn from(e: repo::AuditEvent) -> Self {
        Self {
            id: ID(e.id),
            workspace_id: e.workspace_id.map(ID),
            actor_id: e.actor_id.map(ID),
            actor_email: e.actor_email,
            action: e.action,
            target_type: e.target_type,
            target_id: e.target_id,
            ip: e.ip,
            user_agent: e.user_agent,
            metadata: async_graphql::Json(e.metadata),
            created_at: Time(e.created_at),
        }
    }
}

#[derive(InputObject, Default)]
pub struct AuditEventFilter {
    pub actor_id: Option<ID>,
    /// An action (`auth.login`) or a prefix ending in `.` (`auth.`).
    pub action: Option<String>,
    pub from: Option<Time>,
    pub to: Option<Time>,
}

impl AuditEventFilter {
    fn to_repo(&self, before: Option<String>, limit: Option<i64>) -> Filter {
        Filter {
            actor_id: self.actor_id.as_ref().map(|i| i.0.clone()),
            action: self.action.clone(),
            from: self.from.map(|t| t.0),
            to: self.to.map(|t| t.0),
            before,
            limit,
        }
    }
}

#[derive(SimpleObject)]
pub struct AuditEventPage {
    pub events: Vec<AuditEvent>,
    /// Pass as `before` for the next (older) page; null on the last page.
    pub next_cursor: Option<String>,
}

fn page(mut rows: Vec<repo::AuditEvent>, first: i64) -> AuditEventPage {
    let more = rows.len() as i64 > first;
    rows.truncate(first as usize);
    AuditEventPage {
        next_cursor: if more {
            rows.last().map(|e| e.id.clone())
        } else {
            None
        },
        events: rows.into_iter().map(Into::into).collect(),
    }
}

#[derive(Default)]
pub struct AuditQuery;

#[Object]
impl AuditQuery {
    /// The workspace's audit log, newest first (admins).
    async fn audit_events(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        filter: Option<AuditEventFilter>,
        #[graphql(desc = "Page size (default 50, at most 200).")] first: Option<i32>,
        before: Option<String>,
    ) -> async_graphql::Result<AuditEventPage> {
        let viewer = ctx.viewer_id()?;
        let first = i64::from(first.unwrap_or(50).clamp(1, 200));
        let f = filter.unwrap_or_default().to_repo(before, Some(first + 1));
        let rows = repo::list(ctx.db(), &viewer, &workspace_id, &f)
            .await
            .gql()?;
        Ok(page(rows, first))
    }

    /// The workspace's audit log as CSV (admins; at most 10 000 events).
    async fn audit_events_csv(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        filter: Option<AuditEventFilter>,
    ) -> async_graphql::Result<String> {
        let viewer = ctx.viewer_id()?;
        let f = filter.unwrap_or_default().to_repo(None, None);
        let csv = repo::csv(ctx.db(), &viewer, &workspace_id, &f)
            .await
            .gql()?;
        repo::record_quietly(
            ctx.db(),
            &super::audit_ctx(ctx),
            NewEvent::new("export.audit_log").workspace(workspace_id.0.clone()),
        )
        .await;
        Ok(csv)
    }

    /// The viewer's own security activity (sign-ins, 2FA, sessions, tokens…).
    async fn my_security_activity(
        &self,
        ctx: &Context<'_>,
        #[graphql(desc = "Page size (default 30, at most 100).")] first: Option<i32>,
        before: Option<String>,
    ) -> async_graphql::Result<AuditEventPage> {
        let viewer = ctx.viewer_id()?;
        let first = i64::from(first.unwrap_or(30).clamp(1, 100));
        let f = Filter {
            before,
            limit: Some(first + 1),
            ..Default::default()
        };
        let rows = repo::mine(ctx.db(), &viewer, &f).await.gql()?;
        Ok(page(rows, first))
    }
}

// ---------------------------------------------------------------------------
// The extension
// ---------------------------------------------------------------------------

/// Where a value comes from.
#[derive(Clone, Copy)]
enum Src {
    /// A path in the field's arguments (`input.id`).
    Arg(&'static str),
    /// A path in the field's result, if the client selected it (`id`).
    Data(&'static str),
    /// The viewer.
    Viewer,
}

/// How to find the workspace.
#[derive(Clone, Copy)]
enum Ws {
    Src(Src),
    /// Look it up from the target id in this table's `workspace_id`.
    Of(&'static str),
    None,
}

struct Rule {
    field: &'static str,
    action: &'static str,
    target_type: &'static str,
    target: Src,
    workspace: Ws,
}

const fn rule(
    field: &'static str,
    action: &'static str,
    target_type: &'static str,
    target: Src,
    workspace: Ws,
) -> Rule {
    Rule {
        field,
        action,
        target_type,
        target,
        workspace,
    }
}

use Src::{Arg, Data, Viewer as Me};

/// Root fields (queries and mutations) recorded by [`AuditLog`].
const RULES: &[Rule] = &[
    // Account and sessions.
    rule(
        "changeMyPassword",
        "account.password_changed",
        "teammate",
        Me,
        Ws::None,
    ),
    rule(
        "deleteMyAccount",
        "account.deleted",
        "teammate",
        Me,
        Ws::None,
    ),
    rule(
        "revokeMySession",
        "session.revoked",
        "session",
        Arg("id"),
        Ws::None,
    ),
    rule(
        "revokeMyOtherSessions",
        "session.revoked_others",
        "teammate",
        Me,
        Ws::None,
    ),
    // API tokens and OAuth grants.
    rule(
        "createApiToken",
        "api_token.created",
        "api_token",
        Data("apiToken.id"),
        Ws::None,
    ),
    rule(
        "revokeApiToken",
        "api_token.revoked",
        "api_token",
        Arg("input.id"),
        Ws::None,
    ),
    rule(
        "revokeAuthorizedApp",
        "oauth.grant_revoked",
        "oauth_grant",
        Arg("input.id"),
        Ws::None,
    ),
    // Members, roles and invites.
    rule(
        "setWorkspaceMemberRole",
        "member.role_changed",
        "teammate",
        Arg("input.teammateId"),
        Ws::Src(Arg("input.workspaceId")),
    ),
    rule(
        "updateWorkspaceTeammate",
        "member.role_changed",
        "workspace_teammate",
        Arg("input.id"),
        Ws::Of("workspace_teammates"),
    ),
    rule(
        "createWorkspaceTeammate",
        "member.added",
        "teammate",
        Arg("input.teammateId"),
        Ws::Src(Arg("input.workspaceId")),
    ),
    rule(
        "removeWorkspaceMember",
        "member.removed",
        "teammate",
        Arg("input.teammateId"),
        Ws::Src(Arg("input.workspaceId")),
    ),
    rule(
        "leaveWorkspace",
        "member.left",
        "teammate",
        Me,
        Ws::Src(Arg("input.workspaceId")),
    ),
    rule(
        "createWorkspaceInvite",
        "invite.created",
        "invite",
        Data("invite.id"),
        Ws::Src(Arg("input.workspaceId")),
    ),
    rule(
        "revokeWorkspaceInvite",
        "invite.revoked",
        "invite",
        Arg("input.id"),
        Ws::Of("workspace_invites"),
    ),
    rule(
        "acceptWorkspaceInvite",
        "invite.accepted",
        "workspace",
        Data("id"),
        Ws::Src(Data("id")),
    ),
    // Workspaces.
    rule(
        "createWorkspace",
        "workspace.created",
        "workspace",
        Data("id"),
        Ws::Src(Data("id")),
    ),
    rule(
        "updateWorkspace",
        "workspace.updated",
        "workspace",
        Arg("input.id"),
        Ws::Src(Arg("input.id")),
    ),
    rule(
        "deleteWorkspace",
        "workspace.deleted",
        "workspace",
        Arg("input.workspaceId"),
        Ws::Src(Arg("input.workspaceId")),
    ),
    rule(
        "restoreWorkspace",
        "workspace.restored",
        "workspace",
        Arg("input.workspaceId"),
        Ws::Src(Arg("input.workspaceId")),
    ),
    // Projects.
    rule(
        "setProjectPrivacy",
        "project.privacy_changed",
        "project",
        Arg("input.id"),
        Ws::Of("projects"),
    ),
    rule(
        "archiveProject",
        "project.archived",
        "project",
        Arg("input.id"),
        Ws::Of("projects"),
    ),
    rule(
        "unarchiveProject",
        "project.unarchived",
        "project",
        Arg("input.id"),
        Ws::Of("projects"),
    ),
    rule(
        "deleteProject",
        "project.deleted",
        "project",
        Arg("input.id"),
        Ws::Of("projects"),
    ),
    rule(
        "undeleteProject",
        "project.restored",
        "project",
        Arg("input.id"),
        Ws::Of("projects"),
    ),
    rule(
        "createProjectTeammate",
        "project.member_added",
        "project",
        Arg("input.projectId"),
        Ws::Of("projects"),
    ),
    rule(
        "deleteProjectTeammate",
        "project.member_removed",
        "project_teammate",
        Arg("input.id"),
        Ws::None,
    ),
    // Exports (queries).
    rule(
        "exportProject",
        "export.project",
        "project",
        Arg("projectId"),
        Ws::Of("projects"),
    ),
    rule(
        "exportMyTasks",
        "export.my_tasks",
        "workspace",
        Arg("workspaceId"),
        Ws::Src(Arg("workspaceId")),
    ),
];

/// Argument keys never stored (case-insensitive substrings).
const SECRET_KEYS: &[&str] = &[
    "password",
    "secret",
    "token",
    "code",
    "confirmation",
    "plaintext",
];

fn scrub(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .filter(|(k, _)| {
                    let k = k.to_ascii_lowercase();
                    k != "requestid" && !SECRET_KEYS.iter().any(|s| k.contains(s))
                })
                .map(|(k, v)| (k, scrub(v)))
                .collect::<Map<_, _>>(),
        ),
        Value::Array(a) => Value::Array(a.into_iter().map(scrub).collect()),
        other => other,
    }
}

fn at<'v>(v: &'v Value, path: &str) -> Option<&'v Value> {
    path.split('.').try_fold(v, |v, k| v.get(k))
}

fn str_at(v: &Value, path: &str) -> Option<String> {
    at(v, path).and_then(Value::as_str).map(str::to_owned)
}

/// Records the operations in [`RULES`]; see the module docs.
pub struct AuditLog;

impl ExtensionFactory for AuditLog {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(AuditLogExtension::default())
    }
}

/// A root field of the operation that matches a rule.
struct Call {
    rule: &'static Rule,
    alias: String,
    args: Value,
}

#[derive(Default)]
struct AuditLogExtension {
    doc: Mutex<Option<(ExecutableDocument, Variables)>>,
}

fn rule_for(name: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.field == name)
}

fn calls(doc: &ExecutableDocument, vars: &Variables, operation: Option<&str>) -> Vec<Call> {
    let op = match operation {
        Some(name) => doc
            .operations
            .iter()
            .find(|(n, _)| n.map(|n| n.as_str()) == Some(name))
            .map(|(_, op)| op),
        None => doc.operations.iter().next().map(|(_, op)| op),
    };
    let Some(op) = op else {
        return vec![];
    };
    if op.node.ty == OperationType::Subscription {
        return vec![];
    }
    let mut out = vec![];
    for sel in &op.node.selection_set.node.items {
        let Selection::Field(field) = &sel.node else {
            continue;
        };
        let f = &field.node;
        let Some(rule) = rule_for(f.name.node.as_str()) else {
            continue;
        };
        let mut args = Map::new();
        for (name, value) in &f.arguments {
            let resolved = value
                .node
                .clone()
                .into_const_with(|var| vars.get(&var).cloned().ok_or(()))
                .ok()
                .and_then(|c| c.into_json().ok())
                .unwrap_or(Value::Null);
            args.insert(name.node.to_string(), resolved);
        }
        out.push(Call {
            rule,
            alias: f.response_key().node.to_string(),
            args: Value::Object(args),
        });
    }
    out
}

#[async_graphql::async_trait::async_trait]
impl Extension for AuditLogExtension {
    async fn parse_query(
        &self,
        ctx: &ExtensionContext<'_>,
        query: &str,
        variables: &Variables,
        next: NextParseQuery<'_>,
    ) -> ServerResult<ExecutableDocument> {
        let doc = next.run(ctx, query, variables).await?;
        // Keep the document only when an operation selects an audited field.
        let audited = doc.operations.iter().any(|(_, op)| {
            op.node.selection_set.node.items.iter().any(|s| {
                matches!(&s.node, Selection::Field(f) if rule_for(f.node.name.node.as_str()).is_some())
            })
        });
        if audited {
            *self.doc.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((doc.clone(), variables.clone()));
        }
        Ok(doc)
    }

    async fn execute(
        &self,
        ctx: &ExtensionContext<'_>,
        operation_name: Option<&str>,
        next: NextExecute<'_>,
    ) -> Response {
        let res = next.run(ctx, operation_name).await;
        let calls = {
            let guard = self.doc.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                Some((doc, vars)) => calls(doc, vars, operation_name),
                None => vec![],
            }
        };
        if calls.is_empty() {
            return res;
        }
        let (Some(state), Some(viewer)) = (
            ctx.data_opt::<ApiState>(),
            ctx.data_opt::<Viewer>().and_then(|v| v.teammate_id.clone()),
        ) else {
            return res;
        };
        let meta = ctx.data_opt::<RequestMeta>().cloned().unwrap_or_default();
        let actx = AuditContext {
            actor_id: Some(viewer.clone()),
            ip: meta.ip,
            user_agent: meta.user_agent,
        };
        let data = res.data.clone().into_json().unwrap_or(Value::Null);
        for call in calls {
            let failed = res.errors.iter().any(|e| {
                e.path.first().is_some_and(
                    |p| matches!(p, async_graphql::PathSegment::Field(f) if *f == call.alias),
                )
            }) || data.get(&call.alias).is_none_or(Value::is_null);
            if failed {
                continue;
            }
            let result = data.get(&call.alias).cloned().unwrap_or(Value::Null);
            let resolve = |src: Src| match src {
                Src::Arg(p) => str_at(&call.args, p),
                Src::Data(p) => str_at(&result, p),
                Src::Viewer => Some(viewer.clone()),
            };
            let target = resolve(call.rule.target);
            let workspace = match call.rule.workspace {
                Ws::Src(s) => resolve(s),
                Ws::Of(table) => match &target {
                    Some(id) => sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(format!(
                        r#"SELECT workspace_id FROM "{table}" WHERE id = $1"#
                    )))
                    .bind(id)
                    .fetch_optional(&state.db)
                    .await
                    .ok()
                    .flatten(),
                    None => None,
                },
                Ws::None => None,
            };
            let mut ev = NewEvent::new(call.rule.action).meta(scrub(call.args.clone()));
            ev.target_type = Some(call.rule.target_type.to_owned());
            ev.target_id = target;
            ev.workspace_id = workspace;
            repo::record_quietly(&state.db, &actx, ev).await;
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_secrets() {
        let v = serde_json::json!({"input": {"password": "x", "currentPassword": "y", "id": "1", "requestId": "r", "token": "t", "nested": [{"code": "1", "name": "n"}]}});
        assert_eq!(
            scrub(v),
            serde_json::json!({"input": {"id": "1", "nested": [{"name": "n"}]}})
        );
    }
}
