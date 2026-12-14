//! Workspaces, workspace members and teammates.

use serde_json::Value as Json;

use super::{create, ensure_member, ensure_self, get, opt, update};
use crate::{
    Error, Result,
    db::Db,
    models::{Teammate, Workspace, WorkspaceTeammate},
    onboarding,
    repo::collab::roles::{Role, can_assign, owner_count, require_role},
    seed::{
        self, teammate_task_column, teammate_task_list_status, teammate_task_section,
        teammate_task_tab_status,
    },
};

/// An empty ProseMirror document (`description` is `NOT NULL`).
pub fn empty_doc() -> Json {
    serde_json::json!({ "type": "doc", "content": [] })
}

pub struct CreateWorkspace {
    pub name: String,
    pub created_by: String,
    pub description: Option<Json>,
}

/// `createWorkspace`. Also makes the creator its owner (role `Owner`,
/// `is_owner`) with the per-teammate My Tasks defaults, otherwise nobody could open the new workspace. Only the
/// viewer may be `createdBy`.
pub async fn create_workspace(db: &Db, viewer: &str, input: CreateWorkspace) -> Result<Workspace> {
    ensure_self(viewer, &input.created_by)?;
    let mut tx = db.begin().await?;
    seed::lookups_in(&mut tx).await?;
    let ws: Workspace = create(
        &mut tx,
        vec![
            ("name", input.name.into()),
            ("created_by", input.created_by.clone().into()),
            (
                "description",
                input.description.unwrap_or_else(empty_doc).into(),
            ),
        ],
    )
    .await?;
    create::<WorkspaceTeammate>(
        &mut tx,
        vec![
            ("workspace_id", (&ws.id).into()),
            ("teammate_id", (&input.created_by).into()),
            ("role", "Owner".into()),
            ("is_owner", true.into()),
        ],
    )
    .await?;
    // Same rows as `onboarding::join_workspace`, inside this transaction.
    teammate_task_section::create_for(&mut tx, &input.created_by, &ws.id).await?;
    teammate_task_tab_status::create_for(&mut tx, &input.created_by, &ws.id).await?;
    teammate_task_column::create_for(&mut tx, &input.created_by, &ws.id).await?;
    teammate_task_list_status::create_for(&mut tx, &input.created_by, &ws.id).await?;
    tx.commit().await?;
    Ok(ws)
}

pub struct UpdateWorkspace {
    pub id: String,
    pub name: Option<String>,
    pub created_by: Option<String>,
    pub description: Option<Json>,
}

/// `updateWorkspace`: members (not guests) edit the description; renaming
/// or changing `createdBy` needs an admin (see `repo::collab::roles`).
pub async fn update_workspace(db: &Db, viewer: &str, input: UpdateWorkspace) -> Result<Workspace> {
    ensure_member(db, viewer, &input.id).await?;
    let min = if input.name.is_some() || input.created_by.is_some() {
        Role::Admin
    } else {
        Role::Member
    };
    require_role(db, viewer, &input.id, min).await?;
    let mut tx = db.begin().await?;
    let ws = update::<Workspace>(
        &mut tx,
        &input.id,
        vec![
            ("name", opt(input.name)),
            ("created_by", opt(input.created_by)),
            ("description", opt(input.description)),
        ],
    )
    .await?;
    tx.commit().await?;
    Ok(ws)
}

pub struct CreateWorkspaceTeammate {
    pub workspace_id: String,
    pub teammate_id: String,
    pub role: String,
    pub is_owner: bool,
}

/// `createWorkspaceTeammate` (admins only; adding an owner needs an owner):
/// adds the teammate through [`onboarding::join_workspace`] (membership plus
/// the per-teammate My Tasks rows), then applies `role` / `isOwner`.
/// `Conflict` if already a member.
pub async fn create_workspace_teammate(
    db: &Db,
    viewer: &str,
    input: CreateWorkspaceTeammate,
) -> Result<WorkspaceTeammate> {
    ensure_member(db, viewer, &input.workspace_id).await?;
    let actor = require_role(db, viewer, &input.workspace_id, Role::Admin).await?;
    if !can_assign(
        actor,
        Role::Member,
        Role::from_row(&input.role, input.is_owner),
    ) {
        return Err(Error::Forbidden);
    }
    // The teammate must exist.
    crate::repo::util::find::<Teammate>(db, &input.teammate_id).await?;
    if ensure_member(db, &input.teammate_id, &input.workspace_id)
        .await
        .is_ok()
    {
        return Err(Error::Conflict(
            "teammate is already a member of the workspace".into(),
        ));
    }
    onboarding::join_workspace(db, &input.teammate_id, &input.workspace_id).await?;
    let mut tx = db.begin().await?;
    let row: WorkspaceTeammate = sqlx::query_as(
        r#"UPDATE workspace_teammates SET role = $3, is_owner = $4, updated_at = now()
           WHERE workspace_id = $1 AND teammate_id = $2 RETURNING *"#,
    )
    .bind(&input.workspace_id)
    .bind(&input.teammate_id)
    .bind(&input.role)
    .bind(input.is_owner)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

pub struct UpdateWorkspaceTeammate {
    pub id: String,
    pub workspace_id: Option<String>,
    pub teammate_id: Option<String>,
    pub role: Option<String>,
    pub is_owner: Option<bool>,
}

/// `updateWorkspaceTeammate` (admins of the current and, if moved, the new
/// workspace; owners for changes to or from Owner; never demotes the last owner).
pub async fn update_workspace_teammate(
    db: &Db,
    viewer: &str,
    input: UpdateWorkspaceTeammate,
) -> Result<WorkspaceTeammate> {
    let mut tx = db.begin().await?;
    let current = get::<WorkspaceTeammate>(&mut tx, &input.id).await?;
    ensure_member(db, viewer, &current.workspace_id).await?;
    if let Some(ws) = &input.workspace_id {
        ensure_member(db, viewer, ws).await?;
        require_role(db, viewer, ws, Role::Admin).await?;
    }
    let actor = require_role(db, viewer, &current.workspace_id, Role::Admin).await?;
    let old = Role::from_row(&current.role, current.is_owner);
    let new = Role::from_row(
        input.role.as_deref().unwrap_or(&current.role),
        input.is_owner.unwrap_or(current.is_owner),
    );
    let moved = input
        .workspace_id
        .as_ref()
        .is_some_and(|w| *w != current.workspace_id)
        || input
            .teammate_id
            .as_ref()
            .is_some_and(|t| *t != current.teammate_id);
    if !can_assign(actor, old, new) || (moved && !can_assign(actor, old, Role::Guest)) {
        return Err(Error::Forbidden);
    }
    if old == Role::Owner
        && (new != Role::Owner || moved)
        && owner_count(&mut *tx, &current.workspace_id).await? <= 1
    {
        return Err(Error::Invalid(
            "a workspace needs at least one owner".into(),
        ));
    }
    let row = update::<WorkspaceTeammate>(
        &mut tx,
        &input.id,
        vec![
            ("workspace_id", opt(input.workspace_id)),
            ("teammate_id", opt(input.teammate_id)),
            ("role", opt(input.role)),
            ("is_owner", opt(input.is_owner)),
        ],
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

pub struct CreateTeammate {
    pub name: String,
    pub image: String,
    pub email: String,
}

/// `createTeammate`: a teammate without a password (they cannot sign in until
/// they sign up with the same email). `Conflict` if the email is taken.
pub async fn create_teammate(db: &Db, input: CreateTeammate) -> Result<Teammate> {
    let mut tx = db.begin().await?;
    let row = create::<Teammate>(
        &mut tx,
        vec![
            ("name", input.name.into()),
            ("image", input.image.into()),
            ("email", input.email.into()),
        ],
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

pub struct UpdateTeammate {
    pub id: String,
    pub name: Option<String>,
    pub image: Option<String>,
    pub email: Option<String>,
}

/// `updateTeammate`: only the viewer's own profile.
pub async fn update_teammate(db: &Db, viewer: &str, input: UpdateTeammate) -> Result<Teammate> {
    ensure_self(viewer, &input.id)?;
    // The sign-in email changes only through `changeMyEmail` (security review).
    if let Some(email) = &input.email {
        let current: Option<String> =
            sqlx::query_scalar("SELECT email FROM teammates WHERE id = $1")
                .bind(viewer)
                .fetch_optional(db)
                .await?;
        if !current.is_some_and(|c| c.eq_ignore_ascii_case(email.trim())) {
            return Err(Error::Invalid(
                "change your sign-in email in Settings → Account & security".into(),
            ));
        }
    }
    let mut tx = db.begin().await?;
    let row = update::<Teammate>(
        &mut tx,
        &input.id,
        vec![
            ("name", opt(input.name)),
            ("image", opt(input.image)),
            ("email", opt(input.email)),
        ],
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}
