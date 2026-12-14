//! Project actions: archive, trash (with undo and a 30-day purge), privacy and
//! members, duplication, status updates, brief and links, calendar feeds and
//! the CSV import.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use super::{
    TRASH_DAYS, project_access, project_write_access, random_token,
    views::{ProjectBrief, ProjectLink, StatusUpdate},
};
use crate::{
    Error, Result,
    db::Db,
    id::{Prefixed, new_id},
    models::{self, Project, ProjectTaskSection, ProjectTeammate},
    repo::tasks::default_description,
};

async fn project(conn: &mut PgConnection, id: &str) -> Result<Project> {
    sqlx::query_as("SELECT * FROM projects WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("projects {id}")))
}

/// `archiveProject` / `unarchiveProject`. An archived project leaves the
/// sidebar and becomes read-only; unarchiving needs only read access.
pub async fn set_archived(db: &Db, viewer: &str, id: &str, archived: bool) -> Result<Project> {
    if archived {
        project_write_access(db, viewer, id).await?;
    } else {
        project_access(db, viewer, id).await?;
    }
    let mut tx = db.begin().await?;
    let row: Project = sqlx::query_as(
        r#"UPDATE projects SET archived_at = CASE WHEN $2 THEN COALESCE(archived_at, now()) END,
                  updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(archived)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// `deleteProject`: move the project to the trash (hidden from everyone,
/// restorable for [`TRASH_DAYS`] days).
pub async fn trash(db: &Db, viewer: &str, id: &str) -> Result<Project> {
    project_access(db, viewer, id).await?;
    let mut tx = db.begin().await?;
    let row: Project = sqlx::query_as(
        "UPDATE projects SET deleted_at = now(), updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM favorite_projects WHERE project_id = $1 AND teammate_id = $2")
        .bind(id)
        .bind(viewer)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(row)
}

/// Whether the viewer could see the project if it were not in the trash.
async fn could_see(db: &Db, viewer: &str, p: &Project) -> Result<bool> {
    crate::repo::util::ensure_member(db, viewer, &p.workspace_id).await?;
    if !p.is_private {
        return Ok(true);
    }
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM project_teammates WHERE project_id = $1 AND teammate_id = $2)",
    )
    .bind(&p.id)
    .bind(viewer)
    .fetch_one(db)
    .await?)
}

/// `undeleteProject` (the trash's Undo / Restore).
pub async fn restore(db: &Db, viewer: &str, id: &str) -> Result<Project> {
    let mut tx = db.begin().await?;
    let p = project(&mut tx, id).await?;
    if !could_see(db, viewer, &p).await? {
        return Err(Error::NotFound(format!("projects {id}")));
    }
    if p.deleted_at.is_none() {
        return Ok(p);
    }
    let row: Project = sqlx::query_as(
        "UPDATE projects SET deleted_at = NULL, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// Projects of the workspace in the trash that the viewer could see.
pub async fn trashed(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Project>> {
    crate::repo::util::ensure_member(db, viewer, workspace_id).await?;
    Ok(sqlx::query_as(
        r#"SELECT p.* FROM projects p
           WHERE p.workspace_id = $1 AND p.deleted_at IS NOT NULL
             AND (NOT p.is_private OR EXISTS (SELECT 1 FROM project_teammates pt
                                              WHERE pt.project_id = p.id AND pt.teammate_id = $2))
           ORDER BY p.deleted_at DESC, p.id"#,
    )
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?)
}

/// Archived projects of the workspace the viewer may see.
pub async fn archived(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Project>> {
    crate::repo::util::ensure_member(db, viewer, workspace_id).await?;
    Ok(sqlx::query_as(
        r#"SELECT p.* FROM projects p
           WHERE p.workspace_id = $1 AND p.archived_at IS NOT NULL
             AND planio_project_visible(p.id, $2)
           ORDER BY p.archived_at DESC, p.id"#,
    )
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?)
}

/// Delete one project and everything that only exists for it (placements,
/// sections, members, list settings, activities, files' rows). Tasks stay
/// (they keep their other placements and assignees).
pub async fn hard_delete(conn: &mut PgConnection, id: &str) -> Result<()> {
    for sql in [
        r#"DELETE FROM deleted_workspace_activity_tasks WHERE workspace_activity_id IN
             (SELECT id FROM workspace_activities WHERE project_id = $1)"#,
        r#"DELETE FROM workspace_activity_tasks WHERE workspace_activity_id IN
             (SELECT id FROM workspace_activities WHERE project_id = $1)"#,
        "DELETE FROM workspace_activities WHERE project_id = $1",
        r#"DELETE FROM archived_workspace_activity_tasks WHERE archived_workspace_activity_id IN
             (SELECT id FROM archived_workspace_activities WHERE project_id = $1)"#,
        "DELETE FROM archived_workspace_activities WHERE project_id = $1",
        "DELETE FROM deleted_project_tasks WHERE project_id = $1",
        "DELETE FROM favorite_projects WHERE project_id = $1",
        "DELETE FROM project_task_columns WHERE project_id = $1",
        "DELETE FROM project_task_list_status WHERE project_id = $1",
        "DELETE FROM project_tasks WHERE project_id = $1",
        "DELETE FROM project_task_sections WHERE project_id = $1",
        "DELETE FROM project_teammates WHERE project_id = $1",
        "DELETE FROM task_files WHERE project_id = $1",
        "DELETE FROM projects WHERE id = $1",
    ] {
        sqlx::query(sql).bind(id).execute(&mut *conn).await?;
    }
    Ok(())
}

/// Permanently delete projects that have been in the trash for more than
/// [`TRASH_DAYS`] days (`now` is the reference time). Returns how many were
/// deleted; a project that cannot be deleted is logged and skipped.
pub async fn purge_deleted(db: &Db, now: DateTime<Utc>) -> Result<usize> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM projects WHERE deleted_at IS NOT NULL AND deleted_at < $1 ORDER BY id",
    )
    .bind(now - Duration::days(TRASH_DAYS))
    .fetch_all(db)
    .await?;
    let mut n = 0;
    for id in ids {
        let mut tx = db.begin().await?;
        match hard_delete(&mut tx, &id).await {
            Ok(()) => {
                tx.commit().await?;
                n += 1;
            }
            Err(e) => {
                tracing::warn!(project = %id, error = %e, "could not purge a trashed project");
                tx.rollback().await?;
            }
        }
    }
    Ok(n)
}

/// `setProjectPrivacy`. Making a project private makes the viewer a member
/// first (so they keep access).
pub async fn set_private(db: &Db, viewer: &str, id: &str, private: bool) -> Result<Project> {
    project_write_access(db, viewer, id).await?;
    let mut tx = db.begin().await?;
    if private {
        sqlx::query(
            r#"INSERT INTO project_teammates (id, role, is_owner, project_id, teammate_id)
               SELECT $1, '', false, $2, $3
               WHERE NOT EXISTS (SELECT 1 FROM project_teammates WHERE project_id = $2 AND teammate_id = $3)"#,
        )
        .bind(ProjectTeammate::new_id())
        .bind(id)
        .bind(viewer)
        .execute(&mut *tx)
        .await?;
    }
    let row: Project = sqlx::query_as(
        "UPDATE projects SET is_private = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(private)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// `deleteProjectTeammate` ("Remove from Project"). The last member of a
/// private project cannot be removed.
pub async fn remove_member(
    db: &Db,
    viewer: &str,
    project_teammate_id: &str,
) -> Result<ProjectTeammate> {
    let row: ProjectTeammate = sqlx::query_as("SELECT * FROM project_teammates WHERE id = $1")
        .bind(project_teammate_id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("project_teammates {project_teammate_id}")))?;
    project_write_access(db, viewer, &row.project_id).await?;
    let mut tx = db.begin().await?;
    let p = project(&mut tx, &row.project_id).await?;
    let members: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM project_teammates WHERE project_id = $1")
            .bind(&row.project_id)
            .fetch_one(&mut *tx)
            .await?;
    if p.is_private && members <= 1 {
        return Err(Error::Invalid(
            "a private project needs at least one member".into(),
        ));
    }
    sqlx::query("DELETE FROM project_teammates WHERE id = $1")
        .bind(project_teammate_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(row)
}

/// What `duplicateProject` copies.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DuplicateProject {
    pub name: String,
    /// The tasks (implies `sections`).
    pub tasks: bool,
    pub sections: bool,
    /// The other members (the viewer is always the owner of the copy).
    pub members: bool,
    /// Project and task descriptions.
    pub descriptions: bool,
    /// Task start/due dates and the project's due date, moved by `shift_days`.
    pub dates: bool,
    pub shift_days: i64,
    pub assignees: bool,
    pub subtasks: bool,
    pub tags: bool,
}

/// The new project and the assignments to make (`(task id, assignee id)`,
/// done with `assignTask` afterwards so My Tasks rows are created the usual way).
pub struct Duplicated {
    pub project: Project,
    pub assignments: Vec<(String, String)>,
}

/// Give `to` the tags of `from`.
pub(crate) async fn copy_tags(conn: &mut PgConnection, from: &str, to: &str) -> Result<()> {
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT tag_id FROM task_tags WHERE task_id = $1 EXCEPT SELECT tag_id FROM task_tags WHERE task_id = $2",
    )
    .bind(from)
    .bind(to)
    .fetch_all(&mut *conn)
    .await?;
    for tag in tags {
        sqlx::query("INSERT INTO task_tags (id, tag_id, task_id) VALUES ($1, $2, $3)")
            .bind(models::TaskTag::new_id())
            .bind(tag)
            .bind(to)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Copy one task (and optionally its subtasks) into `conn`; returns the new id.
#[allow(clippy::too_many_arguments)]
async fn copy_task(
    conn: &mut PgConnection,
    viewer: &str,
    src: &models::Task,
    parent: Option<&str>,
    o: &DuplicateProject,
    map: &mut Vec<(String, String)>,
    assignments: &mut Vec<(String, String)>,
) -> Result<String> {
    let shift = |d: Option<DateTime<Utc>>| d.map(|d| d + Duration::days(o.shift_days));
    let id = models::Task::new_id();
    sqlx::query(
        r#"INSERT INTO tasks (id, created_by, name, description, task_parent_id, task_priority_id,
                              due_date, due_time, start_date, task_kind)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"#,
    )
    .bind(&id)
    .bind(viewer)
    .bind(&src.name)
    .bind(if o.descriptions {
        src.description.clone()
    } else {
        default_description()
    })
    .bind(parent)
    .bind(&src.task_priority_id)
    .bind(if o.dates { shift(src.due_date) } else { None })
    .bind(if o.dates { shift(src.due_time) } else { None })
    .bind(if o.dates { shift(src.start_date) } else { None })
    .bind(&src.task_kind)
    .execute(&mut *conn)
    .await?;
    crate::repo::tasks::insert_first_feed(conn, &id, viewer).await?;
    if o.tags {
        copy_tags(conn, &src.id, &id).await?;
    }
    if o.assignees
        && let Some(a) = &src.assignee_id
    {
        assignments.push((id.clone(), a.clone()));
    }
    map.push((src.id.clone(), id.clone()));
    if o.subtasks {
        let subs: Vec<models::Task> = sqlx::query_as(
            "SELECT * FROM tasks WHERE task_parent_id = $1 ORDER BY position, created_at, id",
        )
        .bind(&src.id)
        .fetch_all(&mut *conn)
        .await?;
        for s in subs {
            Box::pin(copy_task(conn, viewer, &s, Some(&id), o, map, assignments)).await?;
        }
    }
    Ok(id)
}

/// `duplicateProject`: a new project in the same workspace (the viewer owns
/// it) with the chosen parts copied, in one transaction.
pub async fn duplicate(db: &Db, viewer: &str, id: &str, o: DuplicateProject) -> Result<Duplicated> {
    let ws = project_access(db, viewer, id).await?;
    let name = o.name.trim();
    if name.is_empty() {
        return Err(Error::Invalid("the project needs a name".into()));
    }
    let mut tx = db.begin().await?;
    let src = project(&mut tx, id).await?;
    let new_project_id = Project::new_id();
    let shift = |d: Option<DateTime<Utc>>| d.map(|d| d + Duration::days(o.shift_days));
    let row: Project = sqlx::query_as(
        r#"INSERT INTO projects (id, name, description, description_title, due_date,
                                 project_base_color_id, project_icon_id, project_light_color_id,
                                 created_by, workspace_id, is_private)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING *"#,
    )
    .bind(&new_project_id)
    .bind(name)
    .bind(if o.descriptions {
        src.description.clone()
    } else {
        crate::repo::workspace::workspaces::empty_doc()
    })
    .bind(if o.descriptions {
        src.description_title.clone()
    } else {
        String::new()
    })
    .bind(if o.dates { shift(src.due_date) } else { None })
    .bind(&src.project_base_color_id)
    .bind(&src.project_icon_id)
    .bind(&src.project_light_color_id)
    .bind(viewer)
    .bind(&ws)
    .bind(src.is_private)
    .fetch_one(&mut *tx)
    .await?;
    // Members: the viewer owns the copy.
    sqlx::query(
        "INSERT INTO project_teammates (id, role, is_owner, project_id, teammate_id) VALUES ($1, '', true, $2, $3)",
    )
    .bind(ProjectTeammate::new_id())
    .bind(&new_project_id)
    .bind(viewer)
    .execute(&mut *tx)
    .await?;
    if o.members {
        let others: Vec<(String, String)> = sqlx::query_as(
            "SELECT teammate_id, role FROM project_teammates WHERE project_id = $1 AND teammate_id <> $2 ORDER BY created_at, id",
        )
        .bind(id)
        .bind(viewer)
        .fetch_all(&mut *tx)
        .await?;
        let mut seen = std::collections::HashSet::new();
        for (teammate, role) in others {
            if !seen.insert(teammate.clone()) {
                continue;
            }
            sqlx::query(
                "INSERT INTO project_teammates (id, role, is_owner, project_id, teammate_id) VALUES ($1, $2, false, $3, $4)",
            )
            .bind(ProjectTeammate::new_id())
            .bind(role)
            .bind(&new_project_id)
            .bind(teammate)
            .execute(&mut *tx)
            .await?;
        }
    }
    // List columns and status, as the source has them.
    let columns: Vec<models::ProjectTaskColumn> =
        sqlx::query_as("SELECT * FROM project_task_columns WHERE project_id = $1 ORDER BY id")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    for c in columns {
        sqlx::query(
            r#"INSERT INTO project_task_columns (id, project_id, task_column_id, width, disabled, customizable, "order")
               VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
        )
        .bind(models::ProjectTaskColumn::new_id())
        .bind(&new_project_id)
        .bind(&c.task_column_id)
        .bind(&c.width)
        .bind(c.disabled)
        .bind(c.customizable)
        .bind(c.order)
        .execute(&mut *tx)
        .await?;
    }
    let statuses: Vec<models::ProjectTaskListStatus> = sqlx::query_as(
        "SELECT * FROM project_task_list_status WHERE project_id = $1 ORDER BY id LIMIT 1",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    for s in statuses {
        sqlx::query(
            r#"INSERT INTO project_task_list_status (id, project_id, task_list_completed_status_id, task_list_sort_status_id)
               VALUES ($1, $2, $3, $4)"#,
        )
        .bind(models::ProjectTaskListStatus::new_id())
        .bind(&new_project_id)
        .bind(&s.task_list_completed_status_id)
        .bind(&s.task_list_sort_status_id)
        .execute(&mut *tx)
        .await?;
    }
    // Sections (and tasks).
    let sections: Vec<ProjectTaskSection> = if o.sections || o.tasks {
        sqlx::query_as(
            "SELECT * FROM project_task_sections WHERE project_id = $1 ORDER BY position, created_at, id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?
    } else {
        vec![]
    };
    let mut assignments = Vec::new();
    let mut map: Vec<(String, String)> = Vec::new();
    if sections.is_empty() {
        sqlx::query("INSERT INTO project_task_sections (id, name, project_id) VALUES ($1, $2, $3)")
            .bind(ProjectTaskSection::new_id())
            .bind(crate::repo::workspace::projects::DEFAULT_SECTION_NAME)
            .bind(&new_project_id)
            .execute(&mut *tx)
            .await?;
    }
    for s in &sections {
        let sid = ProjectTaskSection::new_id();
        sqlx::query(
            "INSERT INTO project_task_sections (id, name, project_id, position) VALUES ($1, $2, $3, $4)",
        )
        .bind(&sid)
        .bind(&s.name)
        .bind(&new_project_id)
        .bind(s.position)
        .execute(&mut *tx)
        .await?;
        if !o.tasks {
            continue;
        }
        let placed: Vec<(models::Task, f64)> = {
            let rows: Vec<(String, f64)> = sqlx::query_as(
                "SELECT task_id, position FROM project_tasks WHERE project_task_section_id = $1 ORDER BY position, created_at, id",
            )
            .bind(&s.id)
            .fetch_all(&mut *tx)
            .await?;
            let mut out = Vec::new();
            for (task_id, pos) in rows {
                let t: models::Task = sqlx::query_as("SELECT * FROM tasks WHERE id = $1")
                    .bind(&task_id)
                    .fetch_one(&mut *tx)
                    .await?;
                out.push((t, pos));
            }
            out
        };
        for (t, pos) in placed {
            let copy = copy_task(&mut tx, viewer, &t, None, &o, &mut map, &mut assignments).await?;
            sqlx::query(
                r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id, position)
                   VALUES ($1, $2, $3, $4, $5)"#,
            )
            .bind(models::ProjectTask::new_id())
            .bind(&new_project_id)
            .bind(&sid)
            .bind(&copy)
            .bind(pos)
            .execute(&mut *tx)
            .await?;
        }
    }
    // Custom fields: the project's own fields, its library links and the
    // copied tasks' values.
    crate::repo::fields::io::copy_project_fields(&mut tx, id, &new_project_id, &map, viewer)
        .await?;
    // Dependencies between copied tasks.
    if !map.is_empty() {
        let old: Vec<String> = map.iter().map(|(o, _)| o.clone()).collect();
        let deps: Vec<(String, String)> = sqlx::query_as(
            "SELECT task_id, depends_on_task_id FROM task_dependencies WHERE task_id = ANY($1) AND depends_on_task_id = ANY($1)",
        )
        .bind(&old)
        .fetch_all(&mut *tx)
        .await?;
        let lookup = |x: &str| map.iter().find(|(o, _)| o == x).map(|(_, n)| n.clone());
        for (a, b) in deps {
            if let (Some(a), Some(b)) = (lookup(&a), lookup(&b)) {
                sqlx::query(
                    "INSERT INTO task_dependencies (id, task_id, depends_on_task_id, created_by) VALUES ($1, $2, $3, $4)",
                )
                .bind(new_id(super::tasks::DEPENDENCY_PREFIX))
                .bind(a)
                .bind(b)
                .bind(viewer)
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    tx.commit().await?;
    Ok(Duplicated {
        project: row,
        assignments,
    })
}

// ---------------------------------------------------------------------------
// Status updates, brief, links
// ---------------------------------------------------------------------------

pub const STATUSES: [&str; 5] = ["ON_TRACK", "AT_RISK", "OFF_TRACK", "ON_HOLD", "COMPLETE"];

pub async fn create_status_update(
    db: &Db,
    viewer: &str,
    project_id: &str,
    status: &str,
    title: &str,
    note: &str,
) -> Result<StatusUpdate> {
    project_write_access(db, viewer, project_id).await?;
    if !STATUSES.contains(&status) {
        return Err(Error::Invalid(format!("unknown status {status}")));
    }
    let mut tx = db.begin().await?;
    let row = sqlx::query_as(
        r#"INSERT INTO project_status_updates (id, project_id, author_id, status, title, note)
           VALUES ($1, $2, $3, $4, $5, $6) RETURNING *"#,
    )
    .bind(new_id(STATUS_UPDATE_PREFIX))
    .bind(project_id)
    .bind(viewer)
    .bind(status)
    .bind(title.trim())
    .bind(note.trim())
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// Delete a status update (its author only).
pub async fn delete_status_update(db: &Db, viewer: &str, id: &str) -> Result<StatusUpdate> {
    let row: StatusUpdate = sqlx::query_as("SELECT * FROM project_status_updates WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("project_status_updates {id}")))?;
    project_write_access(db, viewer, &row.project_id).await?;
    if row.author_id != viewer {
        return Err(Error::Forbidden);
    }
    sqlx::query("DELETE FROM project_status_updates WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(row)
}

pub async fn set_brief(
    db: &Db,
    viewer: &str,
    project_id: &str,
    body: &str,
) -> Result<ProjectBrief> {
    project_write_access(db, viewer, project_id).await?;
    Ok(sqlx::query_as(
        r#"INSERT INTO project_briefs (project_id, body, updated_by) VALUES ($1, $2, $3)
           ON CONFLICT (project_id) DO UPDATE SET body = EXCLUDED.body,
             updated_by = EXCLUDED.updated_by, updated_at = now()
           RETURNING *"#,
    )
    .bind(project_id)
    .bind(body)
    .bind(viewer)
    .fetch_one(db)
    .await?)
}

/// Only `http(s)` and `mailto` links are stored (no `javascript:`).
pub fn valid_link(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    (u.starts_with("https://") || u.starts_with("http://") || u.starts_with("mailto:"))
        && !u.contains(char::is_whitespace)
}

pub async fn create_link(
    db: &Db,
    viewer: &str,
    project_id: &str,
    title: &str,
    url: &str,
) -> Result<ProjectLink> {
    project_write_access(db, viewer, project_id).await?;
    if !valid_link(url) {
        return Err(Error::Invalid(
            "links must start with https://, http:// or mailto:".into(),
        ));
    }
    let title = if title.trim().is_empty() {
        url.trim()
    } else {
        title.trim()
    };
    Ok(sqlx::query_as(
        r#"INSERT INTO project_links (id, project_id, title, url, created_by)
           VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
    )
    .bind(new_id(LINK_PREFIX))
    .bind(project_id)
    .bind(title)
    .bind(url.trim())
    .bind(viewer)
    .fetch_one(db)
    .await?)
}

pub async fn delete_link(db: &Db, viewer: &str, id: &str) -> Result<ProjectLink> {
    let row: ProjectLink = sqlx::query_as("SELECT * FROM project_links WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("project_links {id}")))?;
    project_write_access(db, viewer, &row.project_id).await?;
    sqlx::query("DELETE FROM project_links WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(row)
}

// ---------------------------------------------------------------------------
// Calendar feeds
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct CalendarFeed {
    pub id: String,
    pub project_id: String,
    pub teammate_id: String,
    pub token: String,
    pub created_at: DateTime<Utc>,
}

/// The viewer's feed of the project, if any.
pub async fn calendar_feed(
    db: &Db,
    viewer: &str,
    project_id: &str,
) -> Result<Option<CalendarFeed>> {
    project_access(db, viewer, project_id).await?;
    Ok(sqlx::query_as(
        "SELECT * FROM project_calendar_feeds WHERE project_id = $1 AND teammate_id = $2",
    )
    .bind(project_id)
    .bind(viewer)
    .fetch_optional(db)
    .await?)
}

/// Create the viewer's feed, or give it a new token (the old URL stops working).
pub async fn regenerate_calendar_feed(
    db: &Db,
    viewer: &str,
    project_id: &str,
) -> Result<CalendarFeed> {
    project_access(db, viewer, project_id).await?;
    Ok(sqlx::query_as(
        r#"INSERT INTO project_calendar_feeds (id, project_id, teammate_id, token)
           VALUES ($1, $2, $3, $4)
           ON CONFLICT (project_id, teammate_id) DO UPDATE SET token = EXCLUDED.token, created_at = now()
           RETURNING *"#,
    )
    .bind(new_id(FEED_PREFIX))
    .bind(project_id)
    .bind(viewer)
    .bind(random_token()?)
    .fetch_one(db)
    .await?)
}

/// Revoke the viewer's feed. True when there was one.
pub async fn revoke_calendar_feed(db: &Db, viewer: &str, project_id: &str) -> Result<bool> {
    project_access(db, viewer, project_id).await?;
    let n = sqlx::query(
        "DELETE FROM project_calendar_feeds WHERE project_id = $1 AND teammate_id = $2",
    )
    .bind(project_id)
    .bind(viewer)
    .execute(db)
    .await?
    .rows_affected();
    Ok(n > 0)
}

/// Id prefixes of the planning tables (not entity tables of the generated API).
pub const STATUS_UPDATE_PREFIX: &str = "0PS";
pub const LINK_PREFIX: &str = "0PL";
pub const FEED_PREFIX: &str = "0PC";

// ---------------------------------------------------------------------------
// CSV import
// ---------------------------------------------------------------------------

/// What the CSV import created.
pub struct Imported {
    pub sections: Vec<ProjectTaskSection>,
    pub tasks: Vec<(models::Task, models::ProjectTask)>,
    pub assignments: Vec<(String, String)>,
}

pub(crate) fn parse_date(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.with_timezone(&Utc));
    }
    for f in ["%Y-%m-%d", "%m/%d/%Y", "%d.%m.%Y"] {
        if let Ok(d) = chrono::NaiveDate::parse_from_str(s, f) {
            return d.and_hms_opt(0, 0, 0).map(|t| t.and_utc());
        }
    }
    None
}

/// Most rows one import may create.
pub const MAX_IMPORT_ROWS: usize = 2000;

/// `importProjectCsv`: one task per row. Columns (header names, any case):
/// `Name` (required), `Section`, `Assignee` (email or name of a workspace
/// member), `Start Date`, `Due Date` (YYYY-MM-DD, MM/DD/YYYY or RFC 3339),
/// `Description`, `Completed` (true/yes/1). Unknown sections are created.
/// The CSV export's own columns are accepted, so an export re-imports.
pub async fn import_csv(db: &Db, viewer: &str, project_id: &str, csv: &str) -> Result<Imported> {
    let ws = project_write_access(db, viewer, project_id).await?;
    let rows = super::text::parse_csv(csv);
    let Some((header, body)) = rows.split_first() else {
        return Err(Error::Invalid("the file is empty".into()));
    };
    if body.len() > MAX_IMPORT_ROWS {
        return Err(Error::Invalid(format!(
            "at most {MAX_IMPORT_ROWS} rows can be imported at once"
        )));
    }
    let col = |names: &[&str]| {
        header.iter().position(|h| {
            let h = h.trim().to_ascii_lowercase();
            names.contains(&h.as_str())
        })
    };
    let name_col = col(&["name", "task name", "task", "title"])
        .ok_or_else(|| Error::Invalid("the CSV needs a Name column".into()))?;
    let section_col = col(&["section", "section/column", "column"]);
    let assignee_col = col(&["assignee email", "assignee"]);
    let start_col = col(&["start date", "start", "start_date"]);
    let due_col = col(&["due date", "due", "due_date"]);
    let desc_col = col(&["description", "notes"]);
    let done_col = col(&["completed", "done", "status"]);
    let cell = |r: &[String], c: Option<usize>| {
        c.and_then(|c| r.get(c))
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    };

    let mut tx = db.begin().await?;
    let mut sections: Vec<ProjectTaskSection> = sqlx::query_as(
        "SELECT * FROM project_task_sections WHERE project_id = $1 ORDER BY position, created_at, id",
    )
    .bind(project_id)
    .fetch_all(&mut *tx)
    .await?;
    let members: Vec<(String, String, String)> = sqlx::query_as(
        r#"SELECT t.id, lower(t.email), lower(t.name) FROM teammates t
           JOIN workspace_teammates wt ON wt.teammate_id = t.id WHERE wt.workspace_id = $1"#,
    )
    .bind(&ws)
    .fetch_all(&mut *tx)
    .await?;
    let mut fields =
        crate::repo::fields::io::CsvFieldImporter::new(&mut tx, &ws, Some(project_id), header)
            .await?;
    let mut out = Imported {
        sections: vec![],
        tasks: vec![],
        assignments: vec![],
    };
    for r in body {
        let name = cell(r, Some(name_col));
        if name.is_empty() {
            continue;
        }
        let section_name = cell(r, section_col);
        let section_id = if section_name.is_empty() {
            match sections.first() {
                Some(s) => s.id.clone(),
                None => {
                    let s: ProjectTaskSection = sqlx::query_as(
                        "INSERT INTO project_task_sections (id, name, project_id) VALUES ($1, $2, $3) RETURNING *",
                    )
                    .bind(ProjectTaskSection::new_id())
                    .bind(crate::repo::workspace::projects::DEFAULT_SECTION_NAME)
                    .bind(project_id)
                    .fetch_one(&mut *tx)
                    .await?;
                    sections.push(s.clone());
                    out.sections.push(s.clone());
                    s.id
                }
            }
        } else if let Some(s) = sections
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(&section_name))
        {
            s.id.clone()
        } else {
            let s: ProjectTaskSection = sqlx::query_as(
                "INSERT INTO project_task_sections (id, name, project_id) VALUES ($1, $2, $3) RETURNING *",
            )
            .bind(ProjectTaskSection::new_id())
            .bind(&section_name)
            .bind(project_id)
            .fetch_one(&mut *tx)
            .await?;
            sections.push(s.clone());
            out.sections.push(s.clone());
            s.id
        };
        let completed = matches!(
            cell(r, done_col).to_ascii_lowercase().as_str(),
            "true" | "yes" | "1" | "completed" | "done" | "x"
        );
        let description = cell(r, desc_col);
        let task: models::Task = sqlx::query_as(
            r#"INSERT INTO tasks (id, created_by, name, description, start_date, due_date, completed, completed_at)
               VALUES ($1, $2, $3, $4, $5, $6, $7, CASE WHEN $7 THEN now() END) RETURNING *"#,
        )
        .bind(models::Task::new_id())
        .bind(viewer)
        .bind(name.chars().take(255).collect::<String>())
        .bind(if description.is_empty() {
            default_description()
        } else {
            super::text::text_doc(&description)
        })
        .bind(parse_date(&cell(r, start_col)))
        .bind(parse_date(&cell(r, due_col)))
        .bind(completed)
        .fetch_one(&mut *tx)
        .await?;
        crate::repo::tasks::insert_first_feed(&mut tx, &task.id, viewer).await?;
        let pt: models::ProjectTask = sqlx::query_as(
            r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id)
               VALUES ($1, $2, $3, $4) RETURNING *"#,
        )
        .bind(models::ProjectTask::new_id())
        .bind(project_id)
        .bind(&section_id)
        .bind(&task.id)
        .fetch_one(&mut *tx)
        .await?;
        fields.apply(&mut tx, &task.id, r, viewer).await?;
        let assignee = cell(r, assignee_col).to_lowercase();
        if !assignee.is_empty()
            && let Some((id, _, _)) = members
                .iter()
                .find(|(_, e, n)| *e == assignee || *n == assignee)
        {
            out.assignments.push((task.id.clone(), id.clone()));
        }
        out.tasks.push((task, pt));
    }
    tx.commit().await?;
    Ok(out)
}

/// `setProjectTemplate` ("Convert to template" and back). Templates are
/// listed by "Use a template" and copied with `duplicateProject`.
pub async fn set_template(db: &Db, viewer: &str, id: &str, template: bool) -> Result<Project> {
    project_write_access(db, viewer, id).await?;
    Ok(sqlx::query_as(
        "UPDATE projects SET is_template = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(template)
    .fetch_one(db)
    .await?)
}

/// Views a project can open on.
pub const VIEWS: [&str; 7] = [
    "overview",
    "list",
    "board",
    "timeline",
    "calendar",
    "dashboard",
    "files",
];

/// `setProjectDefaultView` ("Save layout as default"): the tab the project
/// opens on for everyone.
pub async fn set_default_view(db: &Db, viewer: &str, id: &str, view: &str) -> Result<Project> {
    project_write_access(db, viewer, id).await?;
    if !VIEWS.contains(&view) {
        return Err(Error::Invalid(format!("unknown view {view}")));
    }
    Ok(sqlx::query_as(
        "UPDATE projects SET default_view = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(view)
    .fetch_one(db)
    .await?)
}
