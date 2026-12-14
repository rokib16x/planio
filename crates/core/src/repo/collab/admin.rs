//! Workspace administration: members and roles, invites, leave / remove,
//! soft delete + restore, usage stats. See [`super::roles`] for the matrix.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

use super::{
    prefix,
    roles::{Role, can_assign, owner_count, require_role, role_of},
};
use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{self, Workspace},
    onboarding,
};

/// How long an invite link works.
pub const INVITE_TTL_DAYS: i64 = 7;
/// How long a deleted workspace can be restored.
pub const RESTORE_DAYS: i64 = 30;

/// A workspace member with their profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    /// The `workspace_teammates` row id.
    pub id: String,
    pub workspace_id: String,
    pub teammate_id: String,
    pub name: String,
    pub email: String,
    pub image: String,
    #[sqlx(rename = "role")]
    pub raw_role: String,
    pub is_owner: bool,
    pub created_at: DateTime<Utc>,
}

impl Member {
    pub fn role(&self) -> Role {
        Role::from_row(&self.raw_role, self.is_owner)
    }
}

const MEMBER_SQL: &str = r#"SELECT wt.id, wt.workspace_id, wt.teammate_id, t.name, t.email, t.image,
       wt.role, wt.is_owner, wt.created_at
  FROM workspace_teammates wt JOIN teammates t ON t.id = wt.teammate_id"#;

/// Members of the workspace (members only), owners first, then by name.
pub async fn members(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Member>> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{MEMBER_SQL} WHERE wt.workspace_id = $1 ORDER BY wt.is_owner DESC, lower(t.name), t.id"
    )))
    .bind(workspace_id)
    .fetch_all(db)
    .await?)
}

pub(crate) async fn member_in(
    conn: &mut PgConnection,
    workspace_id: &str,
    teammate_id: &str,
) -> Result<Member> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{MEMBER_SQL} WHERE wt.workspace_id = $1 AND wt.teammate_id = $2 LIMIT 1"
    )))
    .bind(workspace_id)
    .bind(teammate_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| Error::NotFound(format!("member {teammate_id}")))
}

/// Lock the workspace's membership rows (serializes owner-count checks).
pub(crate) async fn lock_workspace(conn: &mut PgConnection, workspace_id: &str) -> Result<()> {
    sqlx::query("SELECT 1 FROM workspaces WHERE id = $1 FOR UPDATE")
        .bind(workspace_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("workspace {workspace_id}")))?;
    Ok(())
}

/// Change a member's role. Admins manage non-owners (up to Admin); owners
/// manage everyone. The last owner can't be demoted.
pub async fn set_role(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    teammate_id: &str,
    role: Role,
) -> Result<Member> {
    let mut tx = db.begin().await?;
    lock_workspace(&mut tx, workspace_id).await?;
    let actor = require_role(&mut *tx, viewer, workspace_id, Role::Admin).await?;
    let target = member_in(&mut tx, workspace_id, teammate_id).await?;
    if !can_assign(actor, target.role(), role) {
        return Err(Error::Forbidden);
    }
    if target.role() == Role::Owner
        && role != Role::Owner
        && owner_count(&mut *tx, workspace_id).await? <= 1
    {
        return Err(Error::Invalid(
            "a workspace needs at least one owner".into(),
        ));
    }
    sqlx::query(
        "UPDATE workspace_teammates SET role = $3, is_owner = $4, updated_at = now() WHERE workspace_id = $1 AND teammate_id = $2",
    )
    .bind(workspace_id)
    .bind(teammate_id)
    .bind(role.as_str())
    .bind(role == Role::Owner)
    .execute(&mut *tx)
    .await?;
    let m = member_in(&mut tx, workspace_id, teammate_id).await?;
    tx.commit().await?;
    Ok(m)
}

/// What happened to a removed member's tasks.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedMember {
    pub workspace_id: String,
    pub teammate_id: String,
    /// Tasks given to `reassign_to` (with their new My Tasks rows).
    pub reassigned: Vec<crate::repo::tasks::AssignTaskResult>,
    /// Tasks left without an assignee.
    pub unassigned: Vec<crate::repo::tasks::UnassignTaskResult>,
}

/// Remove `teammate_id` from the workspace: their tasks in the workspace go
/// to `reassign_to` (a member) or are unassigned; they leave the workspace's
/// projects and portfolios. Admins remove non-owners, owners anyone but the
/// last owner. Use [`leave`] to remove yourself.
pub async fn remove_member(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    teammate_id: &str,
    reassign_to: Option<&str>,
) -> Result<RemovedMember> {
    if viewer == teammate_id {
        return leave(db, viewer, workspace_id).await;
    }
    let mut tx = db.begin().await?;
    lock_workspace(&mut tx, workspace_id).await?;
    let actor = require_role(&mut *tx, viewer, workspace_id, Role::Admin).await?;
    let target = member_in(&mut tx, workspace_id, teammate_id).await?;
    if target.role() == Role::Owner && actor != Role::Owner {
        return Err(Error::Forbidden);
    }
    let res = detach(&mut tx, workspace_id, &target, reassign_to).await?;
    tx.commit().await?;
    Ok(res)
}

/// Leave a workspace (any role). The last owner can't leave, and nobody can
/// leave their only workspace. Their assigned tasks are unassigned.
pub async fn leave(db: &Db, viewer: &str, workspace_id: &str) -> Result<RemovedMember> {
    let mut tx = db.begin().await?;
    lock_workspace(&mut tx, workspace_id).await?;
    let me = member_in(&mut tx, workspace_id, viewer)
        .await
        .map_err(|_| Error::Forbidden)?;
    if me.role() == Role::Owner && owner_count(&mut *tx, workspace_id).await? <= 1 {
        return Err(Error::Invalid(
            "you are the last owner: make someone else an owner first".into(),
        ));
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workspace_teammates WHERE teammate_id = $1")
            .bind(viewer)
            .fetch_one(&mut *tx)
            .await?;
    if count <= 1 {
        return Err(Error::Invalid(
            "this is your only workspace: create another one first".into(),
        ));
    }
    let res = detach(&mut tx, workspace_id, &me, None).await?;
    tx.commit().await?;
    Ok(res)
}

pub(crate) async fn detach(
    tx: &mut PgConnection,
    workspace_id: &str,
    target: &Member,
    reassign_to: Option<&str>,
) -> Result<RemovedMember> {
    use crate::repo::tasks::{AssignTaskResult, UnassignTaskResult};
    let who = target.teammate_id.as_str();
    if let Some(to) = reassign_to {
        if to == who {
            return Err(Error::Invalid(
                "can't reassign tasks to the removed member".into(),
            ));
        }
        if role_of(&mut *tx, to, workspace_id).await?.is_none() {
            return Err(Error::Invalid(
                "tasks can only be reassigned to a member".into(),
            ));
        }
    }
    // Their assigned tasks in this workspace (via their My Tasks rows).
    let tasks: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT tt.id, tt.task_id FROM teammate_tasks tt JOIN tasks t ON t.id = tt.task_id
           WHERE tt.workspace_id = $1 AND tt.teammate_id = $2 AND t.assignee_id = $2
           ORDER BY tt.id"#,
    )
    .bind(workspace_id)
    .bind(who)
    .fetch_all(&mut *tx)
    .await?;
    let mut res = RemovedMember {
        workspace_id: workspace_id.to_owned(),
        teammate_id: who.to_owned(),
        ..Default::default()
    };
    let section: Option<String> = match reassign_to {
        Some(to) => sqlx::query_scalar(
            r#"SELECT id FROM teammate_task_sections
               WHERE teammate_id = $1 AND workspace_id = $2 AND assigned ORDER BY created_at, id LIMIT 1"#,
        )
        .bind(to)
        .bind(workspace_id)
        .fetch_optional(&mut *tx)
        .await?,
        None => None,
    };
    for (teammate_task_id, task_id) in tasks {
        sqlx::query("DELETE FROM teammate_tasks WHERE task_id = $1")
            .bind(&task_id)
            .execute(&mut *tx)
            .await?;
        match (reassign_to, &section) {
            (Some(to), Some(section)) => {
                let task: models::Task = sqlx::query_as(
                    "UPDATE tasks SET assignee_id = $2, updated_at = now() WHERE id = $1 RETURNING *",
                )
                .bind(&task_id)
                .bind(to)
                .fetch_one(&mut *tx)
                .await?;
                let teammate_task: models::TeammateTask = sqlx::query_as(
                    r#"INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id)
                       VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
                )
                .bind(models::TeammateTask::new_id())
                .bind(&task_id)
                .bind(to)
                .bind(section)
                .bind(workspace_id)
                .fetch_one(&mut *tx)
                .await?;
                res.reassigned.push(AssignTaskResult {
                    task,
                    teammate_task,
                });
            }
            _ => {
                let task: models::Task = sqlx::query_as(
                    "UPDATE tasks SET assignee_id = NULL, updated_at = now() WHERE id = $1 RETURNING *",
                )
                .bind(&task_id)
                .fetch_one(&mut *tx)
                .await?;
                res.unassigned.push(UnassignTaskResult {
                    task,
                    teammate_task_id,
                });
            }
        }
    }
    sqlx::query(
        "DELETE FROM project_teammates WHERE teammate_id = $2 AND project_id IN (SELECT id FROM projects WHERE workspace_id = $1)",
    )
    .bind(workspace_id)
    .bind(who)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM portfolio_members WHERE teammate_id = $2 AND portfolio_id IN (SELECT id FROM portfolios WHERE workspace_id = $1)",
    )
    .bind(workspace_id)
    .bind(who)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM favorite_workspaces WHERE teammate_id = $2 AND workspace_id = $1")
        .bind(workspace_id)
        .bind(who)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM workspace_teammates WHERE workspace_id = $1 AND teammate_id = $2")
        .bind(workspace_id)
        .bind(who)
        .execute(&mut *tx)
        .await?;
    Ok(res)
}

// ---------------------------------------------------------------------------
// Invites
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    pub id: String,
    pub workspace_id: String,
    pub email: String,
    pub role: String,
    pub invited_by: String,
    pub expires_at: DateTime<Utc>,
    pub accepted_at: Option<DateTime<Utc>>,
    pub accepted_by: Option<String>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// `PENDING`, `ACCEPTED`, `REVOKED` or `EXPIRED`.
impl Invite {
    pub fn status(&self) -> &'static str {
        if self.accepted_at.is_some() {
            "ACCEPTED"
        } else if self.revoked_at.is_some() {
            "REVOKED"
        } else if self.expires_at <= Utc::now() {
            "EXPIRED"
        } else {
            "PENDING"
        }
    }
}

const INVITE_COLS: &str = "id, workspace_id, email, role, invited_by, expires_at, accepted_at, accepted_by, revoked_at, created_at";

fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.trim().as_bytes()))
}

fn new_token() -> Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| Error::Internal(format!("rng: {e}")))?;
    Ok(hex::encode(bytes))
}

fn normalize_email(email: &str) -> Result<String> {
    let e = email.trim().to_lowercase();
    let valid = e.len() <= 254
        && e.split_once('@').is_some_and(|(a, d)| {
            !a.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.')
        })
        && !e
            .chars()
            .any(|c| c.is_whitespace() || c == ',' || c == '<' || c == '>');
    if valid {
        Ok(e)
    } else {
        Err(Error::Invalid(format!(
            "{:?} is not a valid email address",
            email.trim()
        )))
    }
}

/// A new invite and its (one-time visible) token.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedInvite {
    pub invite: Invite,
    pub token: String,
}

/// Invite `email` as `role` (Admin / Member / Guest; admins only). A pending
/// invite for the same email is replaced (its old link stops working).
/// `Conflict` if the email already belongs to a member.
pub async fn create_invite(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    email: &str,
    role: Role,
) -> Result<CreatedInvite> {
    let email = normalize_email(email)?;
    if role == Role::Owner {
        return Err(Error::Invalid(
            "invite as Admin, then make them an owner".into(),
        ));
    }
    let mut tx = db.begin().await?;
    require_role(&mut *tx, viewer, workspace_id, Role::Admin).await?;
    if deleted(&mut tx, workspace_id).await? {
        return Err(Error::NotFound(format!("workspace {workspace_id}")));
    }
    let member: bool = sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM workspace_teammates wt JOIN teammates t ON t.id = wt.teammate_id
           WHERE wt.workspace_id = $1 AND lower(t.email) = $2)"#,
    )
    .bind(workspace_id)
    .bind(&email)
    .fetch_one(&mut *tx)
    .await?;
    if member {
        return Err(Error::Conflict(format!("{email} is already a member")));
    }
    sqlx::query(
        r#"UPDATE workspace_invites SET revoked_at = now(), updated_at = now()
           WHERE workspace_id = $1 AND lower(email) = $2 AND accepted_at IS NULL AND revoked_at IS NULL"#,
    )
    .bind(workspace_id)
    .bind(&email)
    .execute(&mut *tx)
    .await?;
    let token = new_token()?;
    let invite: Invite = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO workspace_invites (id, workspace_id, email, role, token_hash, invited_by, expires_at)
           VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(days => $7)) RETURNING {INVITE_COLS}"#
    )))
    .bind(super::new_id(prefix::INVITE))
    .bind(workspace_id)
    .bind(&email)
    .bind(role.as_str())
    .bind(token_hash(&token))
    .bind(viewer)
    .bind(INVITE_TTL_DAYS as i32)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(CreatedInvite { invite, token })
}

/// Pending invites of the workspace, newest first (admins only).
pub async fn pending_invites(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Invite>> {
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT {INVITE_COLS} FROM workspace_invites
           WHERE workspace_id = $1 AND accepted_at IS NULL AND revoked_at IS NULL
           ORDER BY created_at DESC, id"#
    )))
    .bind(workspace_id)
    .fetch_all(db)
    .await?)
}

/// Revoke a pending invite (admins of its workspace).
pub async fn revoke_invite(db: &Db, viewer: &str, invite_id: &str) -> Result<Invite> {
    let mut tx = db.begin().await?;
    let ws: String = sqlx::query_scalar("SELECT workspace_id FROM workspace_invites WHERE id = $1")
        .bind(invite_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("invite {invite_id}")))?;
    require_role(&mut *tx, viewer, &ws, Role::Admin).await?;
    let invite: Invite = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"UPDATE workspace_invites SET revoked_at = COALESCE(revoked_at, now()), updated_at = now()
           WHERE id = $1 AND accepted_at IS NULL RETURNING {INVITE_COLS}"#
    )))
    .bind(invite_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::Invalid("the invite was already accepted".into()))?;
    tx.commit().await?;
    Ok(invite)
}

/// What the invite page shows before signing in (no auth needed: the token is the secret).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvitePreview {
    pub workspace_id: String,
    pub workspace_name: String,
    pub invited_by_name: String,
    pub email: String,
    pub role: String,
    pub status: String,
    pub expires_at: DateTime<Utc>,
}

async fn invite_by_token(conn: &mut PgConnection, token: &str) -> Result<Invite> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {INVITE_COLS} FROM workspace_invites WHERE token_hash = $1"
    )))
    .bind(token_hash(token))
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| Error::NotFound("invite".into()))
}

pub async fn invite_preview(db: &Db, token: &str) -> Result<InvitePreview> {
    let mut conn = db.acquire().await?;
    let invite = invite_by_token(&mut conn, token).await?;
    if deleted(&mut conn, &invite.workspace_id).await? {
        return Err(Error::NotFound("invite".into()));
    }
    let (workspace_name, invited_by_name): (String, String) = sqlx::query_as(
        "SELECT w.name, t.name FROM workspaces w, teammates t WHERE w.id = $1 AND t.id = $2",
    )
    .bind(&invite.workspace_id)
    .bind(&invite.invited_by)
    .fetch_one(&mut *conn)
    .await?;
    Ok(InvitePreview {
        workspace_id: invite.workspace_id.clone(),
        workspace_name,
        invited_by_name,
        email: invite.email.clone(),
        role: invite.role.clone(),
        status: invite.status().to_owned(),
        expires_at: invite.expires_at,
    })
}

/// Accept an invite as the signed-in teammate, whose email must be the
/// invited one: joins the workspace ([`onboarding::join_workspace`]) with the
/// invited role (an existing member keeps theirs). Returns the workspace.
pub async fn accept_invite(db: &Db, viewer: &str, token: &str) -> Result<(Invite, Workspace)> {
    let mut tx = db.begin().await?;
    let invite = invite_by_token(&mut tx, token).await?;
    if deleted(&mut tx, &invite.workspace_id).await? {
        return Err(Error::NotFound("invite".into()));
    }
    match invite.status() {
        "PENDING" => {}
        "ACCEPTED" if invite.accepted_by.as_deref() == Some(viewer) => {
            let ws = crate::repo::util::find::<Workspace>(db, &invite.workspace_id).await?;
            return Ok((invite, ws));
        }
        "ACCEPTED" => return Err(Error::Invalid("this invite was already used".into())),
        "REVOKED" => return Err(Error::Invalid("this invite was revoked".into())),
        _ => return Err(Error::Invalid("this invite has expired".into())),
    }
    let email: String = sqlx::query_scalar("SELECT email FROM teammates WHERE id = $1")
        .bind(viewer)
        .fetch_one(&mut *tx)
        .await?;
    if email.trim().to_lowercase() != invite.email {
        return Err(Error::Forbidden);
    }
    let claimed: Option<Invite> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"UPDATE workspace_invites SET accepted_at = now(), accepted_by = $2, updated_at = now()
           WHERE id = $1 AND accepted_at IS NULL AND revoked_at IS NULL AND expires_at > now()
           RETURNING {INVITE_COLS}"#
    )))
    .bind(&invite.id)
    .bind(viewer)
    .fetch_optional(&mut *tx)
    .await?;
    let invite = claimed.ok_or_else(|| Error::Invalid("this invite is no longer valid".into()))?;
    let already = role_of(&mut *tx, viewer, &invite.workspace_id)
        .await?
        .is_some();
    tx.commit().await?;
    if !already {
        onboarding::join_workspace(db, viewer, &invite.workspace_id).await?;
        sqlx::query(
            "UPDATE workspace_teammates SET role = $3, updated_at = now() WHERE workspace_id = $1 AND teammate_id = $2 AND NOT is_owner",
        )
        .bind(&invite.workspace_id)
        .bind(viewer)
        .bind(&invite.role)
        .execute(db)
        .await?;
    }
    let ws = crate::repo::util::find::<Workspace>(db, &invite.workspace_id).await?;
    Ok((invite, ws))
}

// ---------------------------------------------------------------------------
// Workspaces
// ---------------------------------------------------------------------------

async fn deleted(conn: &mut PgConnection, workspace_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM workspace_deletions WHERE workspace_id = $1)",
    )
    .bind(workspace_id)
    .fetch_one(&mut *conn)
    .await?)
}

/// Rename the workspace (admins only).
pub async fn rename_workspace(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    name: &str,
) -> Result<Workspace> {
    let name = super::clean_name(name, "the workspace name")?;
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    Ok(sqlx::query_as(
        "UPDATE workspaces SET name = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(workspace_id)
    .bind(name)
    .fetch_one(db)
    .await?)
}

/// Create a workspace owned by the viewer (with the My Tasks defaults).
pub async fn create_workspace(db: &Db, viewer: &str, name: &str) -> Result<Workspace> {
    let name = super::clean_name(name, "the workspace name")?;
    crate::repo::workspace::workspaces::create_workspace(
        db,
        viewer,
        crate::repo::workspace::workspaces::CreateWorkspace {
            name,
            created_by: viewer.to_owned(),
            description: None,
        },
    )
    .await
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletedWorkspace {
    pub id: String,
    pub name: String,
    pub deleted_by: String,
    pub deleted_at: DateTime<Utc>,
    pub restore_until: DateTime<Utc>,
    /// The members at deletion time (to notify them).
    pub member_ids: Vec<String>,
}

#[derive(sqlx::FromRow)]
struct DeletionRow {
    workspace_id: String,
    name: String,
    deleted_by: String,
    deleted_at: DateTime<Utc>,
    restore_until: DateTime<Utc>,
    members: serde_json::Value,
}

impl From<DeletionRow> for DeletedWorkspace {
    fn from(r: DeletionRow) -> Self {
        let member_ids = r
            .members
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|m| {
                        m.get("teammate_id")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            id: r.workspace_id,
            name: r.name,
            deleted_by: r.deleted_by,
            deleted_at: r.deleted_at,
            restore_until: r.restore_until,
            member_ids,
        }
    }
}

const DELETION_SQL: &str = r#"SELECT d.workspace_id, w.name, d.deleted_by, d.deleted_at, d.restore_until, d.members
  FROM workspace_deletions d JOIN workspaces w ON w.id = d.workspace_id"#;

/// Soft-delete a workspace (owners only; `confirm_name` must be its name).
/// Every membership is set aside, so it disappears for all members; pending
/// invites are revoked. An owner can restore it for [`RESTORE_DAYS`] days.
/// Nobody can delete their only workspace.
pub async fn delete_workspace(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    confirm_name: &str,
) -> Result<DeletedWorkspace> {
    let mut tx = db.begin().await?;
    lock_workspace(&mut tx, workspace_id).await?;
    require_role(&mut *tx, viewer, workspace_id, Role::Owner).await?;
    let name: String = sqlx::query_scalar("SELECT name FROM workspaces WHERE id = $1")
        .bind(workspace_id)
        .fetch_one(&mut *tx)
        .await?;
    if confirm_name.trim() != name.trim() {
        return Err(Error::Invalid("type the workspace name to confirm".into()));
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workspace_teammates WHERE teammate_id = $1")
            .bind(viewer)
            .fetch_one(&mut *tx)
            .await?;
    if count <= 1 {
        return Err(Error::Invalid(
            "this is your only workspace: create another one first".into(),
        ));
    }
    sqlx::query(
        r#"INSERT INTO workspace_deletions (workspace_id, deleted_by, members, restore_until)
           SELECT $1, $2, COALESCE(jsonb_agg(to_jsonb(wt) ORDER BY wt.id), '[]'::jsonb),
                  now() + make_interval(days => $3)
           FROM workspace_teammates wt WHERE wt.workspace_id = $1"#,
    )
    .bind(workspace_id)
    .bind(viewer)
    .bind(RESTORE_DAYS as i32)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM workspace_teammates WHERE workspace_id = $1")
        .bind(workspace_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE workspace_invites SET revoked_at = now(), updated_at = now() WHERE workspace_id = $1 AND accepted_at IS NULL AND revoked_at IS NULL",
    )
    .bind(workspace_id)
    .execute(&mut *tx)
    .await?;
    let row: DeletionRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{DELETION_SQL} WHERE d.workspace_id = $1"
    )))
    .bind(workspace_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row.into())
}

/// Deleted workspaces the viewer owned that can still be restored.
pub async fn deleted_workspaces(db: &Db, viewer: &str) -> Result<Vec<DeletedWorkspace>> {
    let rows: Vec<DeletionRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"{DELETION_SQL}
           WHERE d.restore_until > now()
             AND EXISTS (SELECT 1 FROM jsonb_array_elements(d.members) m
                         WHERE m->>'teammate_id' = $1 AND (m->>'is_owner')::boolean)
           ORDER BY d.deleted_at DESC"#
    )))
    .bind(viewer)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Restore a deleted workspace (an owner at deletion time, within the restore window).
pub async fn restore_workspace(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<(Workspace, Vec<String>)> {
    let mut tx = db.begin().await?;
    lock_workspace(&mut tx, workspace_id).await?;
    let row: DeletionRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{DELETION_SQL} WHERE d.workspace_id = $1 FOR UPDATE OF d"
    )))
    .bind(workspace_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("deleted workspace {workspace_id}")))?;
    let was_owner = row.members.as_array().is_some_and(|a| {
        a.iter().any(|m| {
            m.get("teammate_id").and_then(|v| v.as_str()) == Some(viewer)
                && m.get("is_owner").and_then(|v| v.as_bool()) == Some(true)
        })
    });
    if !was_owner {
        return Err(Error::Forbidden);
    }
    if row.restore_until <= Utc::now() {
        return Err(Error::Invalid("the restore period has ended".into()));
    }
    sqlx::query(
        r#"INSERT INTO workspace_teammates (id, role, is_owner, created_at, updated_at, teammate_id, workspace_id)
           SELECT id, role, is_owner, created_at, now(), teammate_id, workspace_id
           FROM jsonb_populate_recordset(NULL::workspace_teammates, $1)
           ON CONFLICT (id) DO NOTHING"#,
    )
    .bind(&row.members)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM workspace_deletions WHERE workspace_id = $1")
        .bind(workspace_id)
        .execute(&mut *tx)
        .await?;
    let ws: Workspace = sqlx::query_as("SELECT * FROM workspaces WHERE id = $1")
        .bind(workspace_id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    let members = DeletedWorkspace::from(row).member_ids;
    Ok((ws, members))
}

// ---------------------------------------------------------------------------
// Usage
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub owners: i64,
    pub admins: i64,
    pub members: i64,
    pub guests: i64,
    pub pending_invites: i64,
    pub projects: i64,
    pub tasks: i64,
    pub completed_tasks: i64,
    pub overdue_tasks: i64,
    pub portfolios: i64,
    pub goals: i64,
    pub messages: i64,
    pub saved_searches: i64,
    pub created_at: Option<DateTime<Utc>>,
}

/// Counts for the Admin Console (admins only).
pub async fn usage(db: &Db, viewer: &str, workspace_id: &str) -> Result<Usage> {
    require_role(db, viewer, workspace_id, Role::Admin).await?;
    let mut u = Usage::default();
    for m in members(db, viewer, workspace_id).await? {
        match m.role() {
            Role::Owner => u.owners += 1,
            Role::Admin => u.admins += 1,
            Role::Member => u.members += 1,
            Role::Guest => u.guests += 1,
        }
    }
    let row: (i64, i64, i64, i64, i64, i64, i64, i64, i64, DateTime<Utc>) = sqlx::query_as(
        r#"WITH ws_tasks AS (
             SELECT pt.task_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id WHERE p.workspace_id = $1
             UNION SELECT task_id FROM teammate_tasks WHERE workspace_id = $1
           )
           SELECT
             (SELECT count(*) FROM workspace_invites WHERE workspace_id = $1 AND accepted_at IS NULL AND revoked_at IS NULL AND expires_at > now()),
             (SELECT count(*) FROM projects WHERE workspace_id = $1),
             (SELECT count(*) FROM ws_tasks),
             (SELECT count(*) FROM tasks t JOIN ws_tasks w ON w.task_id = t.id WHERE t.completed),
             (SELECT count(*) FROM tasks t JOIN ws_tasks w ON w.task_id = t.id WHERE NOT t.completed AND t.due_date < now()),
             (SELECT count(*) FROM portfolios WHERE workspace_id = $1),
             (SELECT count(*) FROM goals WHERE workspace_id = $1),
             (SELECT count(*) FROM workspace_messages WHERE workspace_id = $1),
             (SELECT count(*) FROM saved_searches WHERE workspace_id = $1),
             (SELECT created_at FROM workspaces WHERE id = $1)"#,
    )
    .bind(workspace_id)
    .fetch_one(db)
    .await?;
    u.pending_invites = row.0;
    u.projects = row.1;
    u.tasks = row.2;
    u.completed_tasks = row.3;
    u.overdue_tasks = row.4;
    u.portfolios = row.5;
    u.goals = row.6;
    u.messages = row.7;
    u.saved_searches = row.8;
    u.created_at = Some(row.9);
    Ok(u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails() {
        assert_eq!(
            normalize_email(" Kim@Example.com ").unwrap(),
            "kim@example.com"
        );
        assert!(normalize_email("kim").is_err());
        assert!(normalize_email("kim@localhost").is_err());
        assert!(normalize_email("a b@example.com").is_err());
        assert_eq!(token_hash("abc"), token_hash(" abc "));
    }
}
