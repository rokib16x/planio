//! Projects and project members.

use chrono::{DateTime, Utc};
use serde_json::Value as Json;
use sqlx::PgConnection;

use super::{create, ensure_member, get, opt, project_workspace, update};
use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{
        Project, ProjectBaseColor, ProjectIcon, ProjectLightColor, ProjectTaskColumn,
        ProjectTaskListStatus, ProjectTaskSection, ProjectTeammate, TaskColumn,
        TaskListCompletedStatus, TaskListSortStatus,
    },
    seed::{
        project_task_column, task_list_completed_status::INCOMPLETE, task_list_sort_status::NONE,
        util::id_by,
    },
};

/// Name of the section a new project starts with (also the default name of
/// new sections).
pub const DEFAULT_SECTION_NAME: &str = "Untitled Section";

pub struct CreateProject {
    pub workspace_id: String,
    pub project_base_color_id: Option<String>,
    pub project_light_color_id: Option<String>,
    pub project_icon_id: Option<String>,
    pub created_by: String,
    pub name: String,
    pub description: Option<Json>,
    pub description_title: Option<String>,
    pub due_date: Option<DateTime<Utc>>,
    /// Private to its members (migrations/0008_planning.sql).
    pub is_private: bool,
}

/// The oldest row of a lookup table (default for an omitted color/icon).
async fn first_id<T: Prefixed>(conn: &mut PgConnection) -> Result<String> {
    let sql = format!(
        r#"SELECT id FROM "{}" ORDER BY created_at, id LIMIT 1"#,
        T::TABLE
    );
    sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql))
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("{} (empty lookup table)", T::TABLE)))
}

/// `createProject` (members only; `createdBy` must be a member too).
///
/// A project needs members, columns, a list status and sections to be shown,
/// so this creates, in the same transaction:
/// - `createdBy` as the owner (`project_teammates`, role `""`, `is_owner`);
/// - the seed's default list columns (`project_task_column::DEFAULTS`);
/// - the list status (Incomplete, no sort), as the seed did;
/// - one section, [`DEFAULT_SECTION_NAME`].
///
/// Omitted color/icon ids default to the first row of their lookup table.
pub async fn create_project(db: &Db, viewer: &str, input: CreateProject) -> Result<Project> {
    ensure_member(db, viewer, &input.workspace_id).await?;
    ensure_member(db, &input.created_by, &input.workspace_id)
        .await
        .map_err(|_| Error::Invalid("createdBy is not a member of the workspace".into()))?;
    let mut tx = db.begin().await?;
    let base = match input.project_base_color_id {
        Some(id) => id,
        None => first_id::<ProjectBaseColor>(&mut tx).await?,
    };
    let light = match input.project_light_color_id {
        Some(id) => id,
        None => first_id::<ProjectLightColor>(&mut tx).await?,
    };
    let icon = match input.project_icon_id {
        Some(id) => id,
        None => first_id::<ProjectIcon>(&mut tx).await?,
    };
    let project: Project = create(
        &mut tx,
        vec![
            ("workspace_id", input.workspace_id.into()),
            ("project_base_color_id", base.into()),
            ("project_light_color_id", light.into()),
            ("project_icon_id", icon.into()),
            ("created_by", (&input.created_by).into()),
            ("name", input.name.into()),
            (
                "description",
                input
                    .description
                    .unwrap_or_else(super::workspaces::empty_doc)
                    .into(),
            ),
            (
                "description_title",
                input.description_title.unwrap_or_default().into(),
            ),
            ("due_date", input.due_date.into()),
            ("is_private", input.is_private.into()),
        ],
    )
    .await?;
    create::<ProjectTeammate>(
        &mut tx,
        vec![
            ("project_id", (&project.id).into()),
            ("teammate_id", (&input.created_by).into()),
            ("role", "".into()),
            ("is_owner", true.into()),
        ],
    )
    .await?;
    for (column, width, customizable, order) in project_task_column::DEFAULTS {
        let task_column_id = id_by::<TaskColumn>(&mut tx, "name", column).await?;
        create::<ProjectTaskColumn>(
            &mut tx,
            vec![
                ("task_column_id", task_column_id.into()),
                ("project_id", (&project.id).into()),
                ("width", (*width).into()),
                ("disabled", false.into()),
                ("customizable", (*customizable).into()),
                ("order", (*order).into()),
            ],
        )
        .await?;
    }
    let completed_id = id_by::<TaskListCompletedStatus>(&mut tx, "name", INCOMPLETE).await?;
    let sort_id = id_by::<TaskListSortStatus>(&mut tx, "name", NONE).await?;
    create::<ProjectTaskListStatus>(
        &mut tx,
        vec![
            ("project_id", (&project.id).into()),
            ("task_list_completed_status_id", completed_id.into()),
            ("task_list_sort_status_id", sort_id.into()),
        ],
    )
    .await?;
    create::<ProjectTaskSection>(
        &mut tx,
        vec![
            ("project_id", (&project.id).into()),
            ("name", DEFAULT_SECTION_NAME.into()),
        ],
    )
    .await?;
    tx.commit().await?;
    Ok(project)
}

pub struct UpdateProject {
    pub id: String,
    pub project_base_color_id: Option<String>,
    pub project_light_color_id: Option<String>,
    pub project_icon_id: Option<String>,
    pub created_by: Option<String>,
    pub name: Option<String>,
    pub description: Option<Json>,
    pub description_title: Option<String>,
    pub due_date: Option<DateTime<Utc>>,
    /// Required by the schema; it also moves the project if it differs.
    pub workspace_id: String,
    pub clear_due_date: bool,
}

/// `updateProject` (members of the project's workspace and of `workspaceId`).
pub async fn update_project(db: &Db, viewer: &str, input: UpdateProject) -> Result<Project> {
    let current = project_workspace(db, &input.id).await?;
    ensure_member(db, viewer, &current).await?;
    crate::repo::planning::ensure_project_writable(db, viewer, &input.id).await?;
    if input.workspace_id != current {
        ensure_member(db, viewer, &input.workspace_id).await?;
    }
    // Clear the due date first, then set it if given.
    let due_date = match (input.due_date, input.clear_due_date) {
        (Some(d), _) => Some(Some(d).into()),
        (None, true) => Some(None::<DateTime<Utc>>.into()),
        (None, false) => None,
    };
    let mut tx = db.begin().await?;
    let row = update::<Project>(
        &mut tx,
        &input.id,
        vec![
            ("name", opt(input.name)),
            ("description", opt(input.description)),
            ("description_title", opt(input.description_title)),
            ("due_date", due_date),
            ("workspace_id", Some(input.workspace_id.into())),
            ("project_base_color_id", opt(input.project_base_color_id)),
            ("project_light_color_id", opt(input.project_light_color_id)),
            ("project_icon_id", opt(input.project_icon_id)),
            ("created_by", opt(input.created_by)),
        ],
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

pub struct CreateProjectTeammate {
    pub project_id: String,
    pub teammate_id: String,
    pub role: String,
    pub is_owner: bool,
}

/// `createProjectTeammate` (members of the project's workspace).
pub async fn create_project_teammate(
    db: &Db,
    viewer: &str,
    input: CreateProjectTeammate,
) -> Result<ProjectTeammate> {
    let ws = project_workspace(db, &input.project_id).await?;
    ensure_member(db, viewer, &ws).await?;
    crate::repo::planning::ensure_project_writable(db, viewer, &input.project_id).await?;
    let mut tx = db.begin().await?;
    let row = create::<ProjectTeammate>(
        &mut tx,
        vec![
            ("project_id", input.project_id.into()),
            ("teammate_id", input.teammate_id.into()),
            ("role", input.role.into()),
            ("is_owner", input.is_owner.into()),
        ],
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

pub struct UpdateProjectTeammate {
    pub id: String,
    pub project_id: Option<String>,
    pub teammate_id: Option<String>,
    pub role: Option<String>,
    pub is_owner: Option<bool>,
}

/// `updateProjectTeammate`. Returns the row and its project's workspace id.
pub async fn update_project_teammate(
    db: &Db,
    viewer: &str,
    input: UpdateProjectTeammate,
) -> Result<(ProjectTeammate, String)> {
    let mut tx = db.begin().await?;
    let current = get::<ProjectTeammate>(&mut tx, &input.id).await?;
    ensure_member(
        db,
        viewer,
        &project_workspace(db, &current.project_id).await?,
    )
    .await?;
    crate::repo::planning::ensure_project_writable(db, viewer, &current.project_id).await?;
    if let Some(p) = &input.project_id {
        ensure_member(db, viewer, &project_workspace(db, p).await?).await?;
    }
    let row = update::<ProjectTeammate>(
        &mut tx,
        &input.id,
        vec![
            ("project_id", opt(input.project_id)),
            ("teammate_id", opt(input.teammate_id)),
            ("role", opt(input.role)),
            ("is_owner", opt(input.is_owner)),
        ],
    )
    .await?;
    tx.commit().await?;
    let ws = project_workspace(db, &row.project_id).await?;
    Ok((row, ws))
}

/// `updateProjectTeammateOwner`, in one transaction: clear `is_owner` on every
/// member of the project, then make the teammate the owner, adding them as a member (role `""`) if needed.
/// `workspaceId` must be the project's workspace.
pub async fn update_project_teammate_owner(
    db: &Db,
    viewer: &str,
    teammate_id: &str,
    project_id: &str,
    workspace_id: &str,
) -> Result<ProjectTeammate> {
    let ws = project_workspace(db, project_id).await?;
    if ws != workspace_id {
        return Err(Error::Invalid(
            "project does not belong to the workspace".into(),
        ));
    }
    ensure_member(db, viewer, &ws).await?;
    crate::repo::planning::ensure_project_writable(db, viewer, project_id).await?;
    let mut tx = db.begin().await?;
    sqlx::query(
        "UPDATE project_teammates SET is_owner = false, updated_at = now() WHERE project_id = $1",
    )
    .bind(project_id)
    .execute(&mut *tx)
    .await?;
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT id FROM project_teammates WHERE project_id = $1 AND teammate_id = $2 ORDER BY id LIMIT 1",
    )
    .bind(project_id)
    .bind(teammate_id)
    .fetch_optional(&mut *tx)
    .await?;
    let row = match existing {
        Some(id) => {
            update::<ProjectTeammate>(&mut tx, &id, vec![("is_owner", Some(true.into()))]).await?
        }
        None => {
            create::<ProjectTeammate>(
                &mut tx,
                vec![
                    ("project_id", project_id.into()),
                    ("teammate_id", teammate_id.into()),
                    ("role", "".into()),
                    ("is_owner", true.into()),
                ],
            )
            .await?
        }
    };
    tx.commit().await?;
    Ok(row)
}
