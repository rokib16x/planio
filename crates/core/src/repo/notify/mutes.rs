//! "Mute this task / project": no notifications about it (subtasks and the
//! tasks of a muted project included); the viewer's own reminders still fire.

use crate::{
    Error, Result,
    db::Db,
    repo::{
        planning::{ensure_project_visible, ensure_task_visible},
        util::ensure_member,
    },
};

/// What a mute targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    Task(&'a str),
    Project(&'a str),
}

impl Target<'_> {
    fn id(&self) -> &str {
        match self {
            Target::Task(id) | Target::Project(id) => id,
        }
    }
}

/// The target must be visible to the viewer and belong to the workspace.
async fn check(db: &Db, viewer: &str, workspace_id: &str, target: Target<'_>) -> Result<()> {
    ensure_member(db, viewer, workspace_id).await?;
    let ws: Option<String> = match target {
        Target::Task(id) => {
            ensure_task_visible(db, viewer, id).await?;
            super::task_workspace(db, id).await?
        }
        Target::Project(id) => {
            ensure_project_visible(db, viewer, id).await?;
            sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
                .bind(id)
                .fetch_optional(db)
                .await?
        }
    };
    match ws {
        Some(w) if w == workspace_id => Ok(()),
        Some(_) => Err(Error::Forbidden),
        None => Err(Error::NotFound(target.id().to_owned())),
    }
}

/// Mute or unmute. Returns whether the target is now muted.
pub async fn set(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    target: Target<'_>,
    muted: bool,
) -> Result<bool> {
    check(db, viewer, workspace_id, target).await?;
    if muted {
        sqlx::query(
            "INSERT INTO notification_mutes (teammate_id, target_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(viewer)
        .bind(target.id())
        .execute(db)
        .await?;
    } else {
        sqlx::query("DELETE FROM notification_mutes WHERE teammate_id = $1 AND target_id = $2")
            .bind(viewer)
            .bind(target.id())
            .execute(db)
            .await?;
    }
    Ok(muted)
}

/// Whether the viewer muted exactly this task or project.
pub async fn is_muted(db: &Db, viewer: &str, target_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM notification_mutes WHERE teammate_id = $1 AND target_id = $2)",
    )
    .bind(viewer)
    .bind(target_id)
    .fetch_one(db)
    .await?)
}

/// Whether notifications about the task are muted for the viewer, directly or
/// through its project / parent (`planio_notify_muted`).
pub async fn task_muted(db: &Db, viewer: &str, task_id: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT planio_notify_muted($1, $2, NULL)")
            .bind(viewer)
            .bind(task_id)
            .fetch_one(db)
            .await?,
    )
}

/// Ids the viewer muted (tasks and projects).
pub async fn muted_ids(db: &Db, viewer: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT target_id FROM notification_mutes WHERE teammate_id = $1 ORDER BY created_at",
    )
    .bind(viewer)
    .fetch_all(db)
    .await?)
}
