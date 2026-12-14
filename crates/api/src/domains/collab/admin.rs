//! Workspace administration: members, roles, invites, leave / remove,
//! delete / restore, usage. Logic and permission checks live in
//! `planio_core::repo::collab::admin` (roles matrix in `…::roles`).

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    events::EventBus,
    repo::collab::{admin as repo, roles::Role},
};

use super::{
    events::{MEMBERS_CHANGED, MY_MEMBERSHIP_CHANGED, MembershipBus},
    mail,
    types::*,
};
use crate::{
    context::{CtxExt, GqlResult},
    generated::objects::Workspace,
    subscription::{Scope, subscribe},
};

#[derive(InputObject)]
pub struct CreateWorkspaceInviteInput {
    pub workspace_id: ID,
    pub email: String,
    pub role: WorkspaceRole,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct RevokeWorkspaceInviteInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct AcceptWorkspaceInviteInput {
    pub token: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetWorkspaceMemberRoleInput {
    pub workspace_id: ID,
    pub teammate_id: ID,
    pub role: WorkspaceRole,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct RemoveWorkspaceMemberInput {
    pub workspace_id: ID,
    pub teammate_id: ID,
    /// Give their tasks to this member; null unassigns them.
    pub reassign_to_id: Option<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct LeaveWorkspaceInput {
    pub workspace_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteWorkspaceInput {
    pub workspace_id: ID,
    /// Must equal the workspace's name.
    pub confirm_name: String,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct RestoreWorkspaceInput {
    pub workspace_id: ID,
    pub request_id: String,
}

fn emit_members(
    bus: &EventBus,
    workspace_id: &str,
    request_id: &str,
    teammate_id: &str,
    kind: &str,
    member: Option<repo::Member>,
) {
    bus.emit(
        MEMBERS_CHANGED,
        workspace_id,
        request_id,
        "",
        &MembershipBus {
            workspace_id: workspace_id.to_owned(),
            teammate_id: teammate_id.to_owned(),
            kind: kind.to_owned(),
            member,
        },
    );
}

/// Tell one teammate (all their tabs) that their membership changed.
fn emit_mine(bus: &EventBus, workspace_id: &str, request_id: &str, teammate_id: &str, kind: &str) {
    bus.emit(
        MY_MEMBERSHIP_CHANGED,
        workspace_id,
        request_id,
        teammate_id,
        &MembershipBus {
            workspace_id: workspace_id.to_owned(),
            teammate_id: teammate_id.to_owned(),
            kind: kind.to_owned(),
            member: None,
        },
    );
}

/// Broadcast the task changes of a removal like `assignTask` / `unassignTask` do.
fn emit_task_moves(bus: &EventBus, request_id: &str, r: &repo::RemovedMember) {
    for a in &r.reassigned {
        bus.emit("taskAssigned", &r.workspace_id, request_id, "", a);
    }
    for u in &r.unassigned {
        bus.emit("taskUnassigned", &r.workspace_id, request_id, "", u);
    }
}

#[derive(Default)]
pub struct AdminQuery;

#[Object]
impl AdminQuery {
    /// Members of a workspace with their roles (members only).
    async fn workspace_members(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<WorkspaceMember>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::members(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// The viewer's role in a workspace (`FORBIDDEN` if not a member).
    async fn my_workspace_role(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<WorkspaceRole> {
        let viewer = ctx.viewer_id()?;
        let role =
            planio_core::repo::collab::require_role(ctx.db(), &viewer, &workspace_id, Role::Guest)
                .await
                .gql()?;
        Ok(role.into())
    }

    /// Pending invites (admins only).
    async fn workspace_invites(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<WorkspaceInvite>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::pending_invites(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// What an invite link is for. No sign-in needed (the token is the secret).
    async fn invite_preview(
        &self,
        ctx: &Context<'_>,
        token: String,
    ) -> async_graphql::Result<InvitePreview> {
        Ok(repo::invite_preview(ctx.db(), &token).await.gql()?.into())
    }

    /// Workspaces the viewer owned that were deleted and can still be restored.
    async fn deleted_workspaces(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<DeletedWorkspace>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::deleted_workspaces(ctx.db(), &viewer).await.gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Counts for the Admin Console (admins only).
    async fn workspace_usage(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<WorkspaceUsage> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::usage(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?
            .into())
    }
}

#[derive(Default)]
pub struct AdminMutation;

#[Object]
impl AdminMutation {
    /// Invite an email address (admins). Returns the link token; an email is
    /// also sent when SMTP is configured.
    async fn create_workspace_invite(
        &self,
        ctx: &Context<'_>,
        input: CreateWorkspaceInviteInput,
    ) -> async_graphql::Result<CreatedWorkspaceInvite> {
        let viewer = ctx.viewer_id()?;
        let created = repo::create_invite(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.email,
            input.role.into(),
        )
        .await
        .gql()?;
        let path = format!("/invite/{}", created.token);
        let email_sent = if mail::configured() {
            let names: Option<(String, String)> = sqlx::query_as(
                "SELECT w.name, t.name FROM workspaces w, teammates t WHERE w.id = $1 AND t.id = $2",
            )
            .bind(input.workspace_id.as_str())
            .bind(&viewer)
            .fetch_optional(ctx.db())
            .await
            .gql()?;
            match names {
                Some((ws, inviter)) => {
                    mail::send_invite(&created.invite.email, &ws, &inviter, &path).await
                }
                None => false,
            }
        } else {
            false
        };
        emit_members(
            ctx.bus(),
            &input.workspace_id,
            &input.request_id,
            "",
            "INVITES_CHANGED",
            None,
        );
        Ok(CreatedWorkspaceInvite {
            invite: created.invite.into(),
            token: created.token,
            path,
            email_sent,
        })
    }

    async fn revoke_workspace_invite(
        &self,
        ctx: &Context<'_>,
        input: RevokeWorkspaceInviteInput,
    ) -> async_graphql::Result<WorkspaceInvite> {
        let viewer = ctx.viewer_id()?;
        let invite = repo::revoke_invite(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        emit_members(
            ctx.bus(),
            &invite.workspace_id,
            &input.request_id,
            "",
            "INVITES_CHANGED",
            None,
        );
        Ok(invite.into())
    }

    /// Join the invite's workspace as the signed-in teammate (their email must
    /// be the invited one).
    async fn accept_workspace_invite(
        &self,
        ctx: &Context<'_>,
        input: AcceptWorkspaceInviteInput,
    ) -> async_graphql::Result<Workspace> {
        let viewer = ctx.viewer_id()?;
        let (_, ws) = repo::accept_invite(ctx.db(), &viewer, &input.token)
            .await
            .gql()?;
        let member = repo::members(ctx.db(), &viewer, &ws.id)
            .await
            .gql()?
            .into_iter()
            .find(|m| m.teammate_id == viewer);
        emit_members(
            ctx.bus(),
            &ws.id,
            &input.request_id,
            &viewer,
            "JOINED",
            member,
        );
        emit_mine(ctx.bus(), &ws.id, &input.request_id, &viewer, "JOINED");
        Ok(Workspace(ws))
    }

    async fn set_workspace_member_role(
        &self,
        ctx: &Context<'_>,
        input: SetWorkspaceMemberRoleInput,
    ) -> async_graphql::Result<WorkspaceMember> {
        let viewer = ctx.viewer_id()?;
        let m = repo::set_role(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.teammate_id,
            input.role.into(),
        )
        .await
        .gql()?;
        emit_members(
            ctx.bus(),
            &input.workspace_id,
            &input.request_id,
            &input.teammate_id,
            "ROLE_CHANGED",
            Some(m.clone()),
        );
        emit_mine(
            ctx.bus(),
            &input.workspace_id,
            &input.request_id,
            &input.teammate_id,
            "ROLE_CHANGED",
        );
        Ok(m.into())
    }

    /// Remove a member; their tasks in the workspace are reassigned or unassigned.
    async fn remove_workspace_member(
        &self,
        ctx: &Context<'_>,
        input: RemoveWorkspaceMemberInput,
    ) -> async_graphql::Result<RemoveWorkspaceMemberPayload> {
        let viewer = ctx.viewer_id()?;
        let r = repo::remove_member(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.teammate_id,
            input.reassign_to_id.as_ref().map(|i| i.as_str()),
        )
        .await
        .gql()?;
        emit_task_moves(ctx.bus(), &input.request_id, &r);
        let kind = if viewer == r.teammate_id {
            "LEFT"
        } else {
            "REMOVED"
        };
        emit_members(
            ctx.bus(),
            &r.workspace_id,
            &input.request_id,
            &r.teammate_id,
            kind,
            None,
        );
        emit_mine(
            ctx.bus(),
            &r.workspace_id,
            &input.request_id,
            &r.teammate_id,
            kind,
        );
        Ok((&r).into())
    }

    /// Leave a workspace (not the last owner, not your only workspace).
    async fn leave_workspace(
        &self,
        ctx: &Context<'_>,
        input: LeaveWorkspaceInput,
    ) -> async_graphql::Result<RemoveWorkspaceMemberPayload> {
        let viewer = ctx.viewer_id()?;
        let r = repo::leave(ctx.db(), &viewer, &input.workspace_id)
            .await
            .gql()?;
        emit_task_moves(ctx.bus(), &input.request_id, &r);
        emit_members(
            ctx.bus(),
            &r.workspace_id,
            &input.request_id,
            &viewer,
            "LEFT",
            None,
        );
        emit_mine(
            ctx.bus(),
            &r.workspace_id,
            &input.request_id,
            &viewer,
            "LEFT",
        );
        Ok((&r).into())
    }

    /// Soft-delete a workspace (owners; restorable for 30 days).
    async fn delete_workspace(
        &self,
        ctx: &Context<'_>,
        input: DeleteWorkspaceInput,
    ) -> async_graphql::Result<DeletedWorkspace> {
        let viewer = ctx.viewer_id()?;
        let d = repo::delete_workspace(ctx.db(), &viewer, &input.workspace_id, &input.confirm_name)
            .await
            .gql()?;
        emit_members(
            ctx.bus(),
            &d.id,
            &input.request_id,
            "",
            "WORKSPACE_DELETED",
            None,
        );
        for m in &d.member_ids {
            emit_mine(ctx.bus(), &d.id, &input.request_id, m, "WORKSPACE_DELETED");
        }
        Ok(d.into())
    }

    async fn restore_workspace(
        &self,
        ctx: &Context<'_>,
        input: RestoreWorkspaceInput,
    ) -> async_graphql::Result<Workspace> {
        let viewer = ctx.viewer_id()?;
        let (ws, members) = repo::restore_workspace(ctx.db(), &viewer, &input.workspace_id)
            .await
            .gql()?;
        for m in &members {
            emit_mine(
                ctx.bus(),
                &ws.id,
                &input.request_id,
                m,
                "WORKSPACE_RESTORED",
            );
        }
        Ok(Workspace(ws))
    }
}

#[derive(Default)]
pub struct AdminSubscription;

#[Subscription]
impl AdminSubscription {
    /// Members, roles and invites of a workspace changed (members only).
    async fn workspace_members_changed(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = MembershipEvent> + use<>> {
        let viewer = ctx.viewer_id()?;
        planio_core::repo::collab::require_role(ctx.db(), &viewer, &workspace_id, Role::Guest)
            .await
            .gql()?;
        Ok(subscribe::<MembershipBus>(
            ctx.bus(),
            MEMBERS_CHANGED,
            Scope::Workspace(&workspace_id),
            request_id,
        )
        .map(Into::into))
    }

    /// The viewer's own memberships changed (joined, role changed, removed,
    /// workspace deleted / restored), in any workspace.
    async fn my_membership_changed(
        &self,
        ctx: &Context<'_>,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = MembershipEvent> + use<>> {
        let viewer = ctx.viewer_id()?;
        Ok(subscribe::<MembershipBus>(
            ctx.bus(),
            MY_MEMBERSHIP_CHANGED,
            Scope::Key(&viewer),
            request_id,
        )
        .map(Into::into))
    }
}
