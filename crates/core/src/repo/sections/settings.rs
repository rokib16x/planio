//! Task sections, task columns, list statuses and the My Tasks tab status.
//! Updates only touch the fields that are given and bump `updated_at`.

use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{
        ProjectTaskColumn, ProjectTaskListStatus, TaskSection, TeammateTaskColumn,
        TeammateTaskListStatus, TeammateTaskTabStatus,
    },
};

fn not_found<T>(table: &str, id: &str) -> impl FnOnce() -> Result<T> {
    let msg = format!("{table} {id}");
    move || Err(Error::NotFound(msg))
}

// ---- task_sections -------------------------------------------------------

pub async fn create_task_section(db: &Db, name: &str) -> Result<TaskSection> {
    Ok(
        sqlx::query_as("INSERT INTO task_sections (id, name) VALUES ($1, $2) RETURNING *")
            .bind(TaskSection::new_id())
            .bind(name)
            .fetch_one(db)
            .await?,
    )
}

pub async fn update_task_section(db: &Db, id: &str, name: Option<&str>) -> Result<TaskSection> {
    let row = sqlx::query_as(
        "UPDATE task_sections SET name = COALESCE($2, name), updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(name)
    .fetch_optional(db)
    .await?;
    row.map_or_else(not_found("task_sections", id), Ok)
}

// ---- teammate_task_columns -----------------------------------------------

pub struct NewColumn<'a> {
    pub task_column_id: &'a str,
    pub width: &'a str,
    pub disabled: bool,
    pub customizable: bool,
    pub order: i32,
}

#[derive(Default)]
pub struct ColumnPatch<'a> {
    pub width: Option<&'a str>,
    pub disabled: Option<bool>,
    pub customizable: Option<bool>,
    pub order: Option<i32>,
}

fn validate_width(width: Option<&str>) -> Result<()> {
    // `width` must be 1 to 255 characters.
    match width {
        Some(w) if w.is_empty() || w.chars().count() > 255 => {
            Err(Error::Invalid("width must be 1 to 255 characters".into()))
        }
        _ => Ok(()),
    }
}

/// The workspace a new teammate task column belongs to. The input has no
/// `workspaceId`, so this uses the teammate's only workspace and rejects the
/// call if there are several.
pub async fn teammate_only_workspace(db: &Db, teammate_id: &str) -> Result<String> {
    let mut ws: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT workspace_id FROM workspace_teammates WHERE teammate_id = $1 ORDER BY workspace_id LIMIT 2",
    )
    .bind(teammate_id)
    .fetch_all(db)
    .await?;
    match ws.len() {
        1 => Ok(ws.remove(0)),
        0 => Err(Error::NotFound(format!(
            "workspace of teammate {teammate_id}"
        ))),
        _ => Err(Error::Invalid(format!(
            "teammate {teammate_id} belongs to several workspaces; cannot infer the column's workspace"
        ))),
    }
}

pub async fn create_teammate_task_column(
    db: &Db,
    teammate_id: &str,
    workspace_id: &str,
    c: &NewColumn<'_>,
) -> Result<TeammateTaskColumn> {
    validate_width(Some(c.width))?;
    Ok(sqlx::query_as(
        r#"INSERT INTO teammate_task_columns (id, teammate_id, workspace_id, task_column_id, width, disabled, customizable, "order")
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING *"#,
    )
    .bind(TeammateTaskColumn::new_id())
    .bind(teammate_id)
    .bind(workspace_id)
    .bind(c.task_column_id)
    .bind(c.width)
    .bind(c.disabled)
    .bind(c.customizable)
    .bind(c.order)
    .fetch_one(db)
    .await?)
}

pub async fn update_teammate_task_column(
    db: &Db,
    id: &str,
    p: &ColumnPatch<'_>,
) -> Result<TeammateTaskColumn> {
    validate_width(p.width)?;
    let row = sqlx::query_as(
        r#"UPDATE teammate_task_columns SET width = COALESCE($2, width), disabled = COALESCE($3, disabled),
             customizable = COALESCE($4, customizable), "order" = COALESCE($5, "order"), updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(p.width)
    .bind(p.disabled)
    .bind(p.customizable)
    .bind(p.order)
    .fetch_optional(db)
    .await?;
    row.map_or_else(not_found("teammate_task_columns", id), Ok)
}

/// Columns by id (for authorization before `update_teammate_task_column_order`).
pub async fn teammate_task_columns(db: &Db, ids: &[String]) -> Result<Vec<TeammateTaskColumn>> {
    Ok(
        sqlx::query_as("SELECT * FROM teammate_task_columns WHERE id = ANY($1) ORDER BY id")
            .bind(ids)
            .fetch_all(db)
            .await?,
    )
}

/// Set each column's `order` to its position in `ids` (`UpdateOrder`).
/// Returns the updated columns in the given order.
pub async fn update_teammate_task_column_order(
    db: &Db,
    ids: &[String],
) -> Result<Vec<TeammateTaskColumn>> {
    if ids.is_empty() {
        return Err(Error::Invalid("ids must not be empty".into()));
    }
    let mut tx = db.begin().await?;
    let mut out = Vec::with_capacity(ids.len());
    for (i, id) in ids.iter().enumerate() {
        let order = i32::try_from(i).map_err(|_| Error::Invalid("too many ids".into()))?;
        let row: Option<TeammateTaskColumn> = sqlx::query_as(
            r#"UPDATE teammate_task_columns SET "order" = $2, updated_at = now() WHERE id = $1 RETURNING *"#,
        )
        .bind(id)
        .bind(order)
        .fetch_optional(&mut *tx)
        .await?;
        out.push(row.ok_or_else(|| Error::NotFound(format!("teammate_task_columns {id}")))?);
    }
    tx.commit().await?;
    Ok(out)
}

// ---- project_task_columns ------------------------------------------------

pub async fn create_project_task_column(
    db: &Db,
    project_id: &str,
    c: &NewColumn<'_>,
) -> Result<ProjectTaskColumn> {
    validate_width(Some(c.width))?;
    Ok(sqlx::query_as(
        r#"INSERT INTO project_task_columns (id, project_id, task_column_id, width, disabled, customizable, "order")
           VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING *"#,
    )
    .bind(ProjectTaskColumn::new_id())
    .bind(project_id)
    .bind(c.task_column_id)
    .bind(c.width)
    .bind(c.disabled)
    .bind(c.customizable)
    .bind(c.order)
    .fetch_one(db)
    .await?)
}

pub async fn update_project_task_column(
    db: &Db,
    id: &str,
    p: &ColumnPatch<'_>,
) -> Result<ProjectTaskColumn> {
    validate_width(p.width)?;
    let row = sqlx::query_as(
        r#"UPDATE project_task_columns SET width = COALESCE($2, width), disabled = COALESCE($3, disabled),
             customizable = COALESCE($4, customizable), "order" = COALESCE($5, "order"), updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(p.width)
    .bind(p.disabled)
    .bind(p.customizable)
    .bind(p.order)
    .fetch_optional(db)
    .await?;
    row.map_or_else(not_found("project_task_columns", id), Ok)
}

// ---- teammate_task_list_status -------------------------------------------

pub async fn create_teammate_task_list_status(
    db: &Db,
    workspace_id: &str,
    teammate_id: &str,
    completed_status_id: &str,
    sort_status_id: &str,
) -> Result<TeammateTaskListStatus> {
    Ok(sqlx::query_as(
        "INSERT INTO teammate_task_list_status (id, workspace_id, teammate_id, task_list_completed_status_id, \
         task_list_sort_status_id) VALUES ($1, $2, $3, $4, $5) RETURNING *",
    )
    .bind(TeammateTaskListStatus::new_id())
    .bind(workspace_id)
    .bind(teammate_id)
    .bind(completed_status_id)
    .bind(sort_status_id)
    .fetch_one(db)
    .await?)
}

#[derive(Default)]
pub struct ListStatusPatch<'a> {
    pub workspace_id: Option<&'a str>,
    pub teammate_id: Option<&'a str>,
    pub project_id: Option<&'a str>,
    pub completed_status_id: Option<&'a str>,
    pub sort_status_id: Option<&'a str>,
    /// `TaskListCompletedStatusCode`; wins over `completed_status_id`.
    pub completed_status_code: Option<&'a str>,
    /// `TaskListSortStatusCode`; wins over `sort_status_id`.
    pub sort_status_code: Option<&'a str>,
}

pub async fn update_teammate_task_list_status(
    db: &Db,
    id: &str,
    p: &ListStatusPatch<'_>,
) -> Result<TeammateTaskListStatus> {
    let mut tx = db.begin().await?;
    let completed = match p.completed_status_code {
        Some(code) => Some(status_id(&mut tx, "task_list_completed_status", code).await?),
        None => p.completed_status_id.map(str::to_owned),
    };
    let sort = match p.sort_status_code {
        Some(code) => Some(status_id(&mut tx, "task_list_sort_status", code).await?),
        None => p.sort_status_id.map(str::to_owned),
    };
    let row: Option<TeammateTaskListStatus> = sqlx::query_as(
        "UPDATE teammate_task_list_status SET teammate_id = COALESCE($2, teammate_id), \
         task_list_completed_status_id = COALESCE($3, task_list_completed_status_id), \
         task_list_sort_status_id = COALESCE($4, task_list_sort_status_id), \
         workspace_id = COALESCE($5, workspace_id), updated_at = now() \
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(p.teammate_id)
    .bind(completed)
    .bind(sort)
    .bind(p.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    let row = row.map_or_else(not_found("teammate_task_list_status", id), Ok)?;
    tx.commit().await?;
    Ok(row)
}

async fn status_id(conn: &mut sqlx::PgConnection, table: &str, code: &str) -> Result<String> {
    let sql = format!(r#"SELECT id FROM "{table}" WHERE status_code = $1 ORDER BY id LIMIT 2"#);
    let mut ids: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(code)
        .fetch_all(conn)
        .await?;
    match ids.len() {
        1 => Ok(ids.remove(0)),
        0 => Err(Error::NotFound(format!("{table} {code}"))),
        _ => Err(Error::Invalid(format!("{table} {code} not singular"))),
    }
}

// ---- project_task_list_status --------------------------------------------

pub async fn create_project_task_list_status(
    db: &Db,
    project_id: &str,
    completed_status_id: &str,
    sort_status_id: &str,
) -> Result<ProjectTaskListStatus> {
    Ok(sqlx::query_as(
        "INSERT INTO project_task_list_status (id, project_id, task_list_completed_status_id, \
         task_list_sort_status_id) VALUES ($1, $2, $3, $4) RETURNING *",
    )
    .bind(ProjectTaskListStatus::new_id())
    .bind(project_id)
    .bind(completed_status_id)
    .bind(sort_status_id)
    .fetch_one(db)
    .await?)
}

pub async fn update_project_task_list_status(
    db: &Db,
    id: &str,
    p: &ListStatusPatch<'_>,
) -> Result<ProjectTaskListStatus> {
    let row = sqlx::query_as(
        "UPDATE project_task_list_status SET project_id = COALESCE($2, project_id), \
         task_list_completed_status_id = COALESCE($3, task_list_completed_status_id), \
         task_list_sort_status_id = COALESCE($4, task_list_sort_status_id), updated_at = now() \
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(p.project_id)
    .bind(p.completed_status_id)
    .bind(p.sort_status_id)
    .fetch_optional(db)
    .await?;
    row.map_or_else(not_found("project_task_list_status", id), Ok)
}

// ---- teammate_task_tab_status --------------------------------------------

pub async fn create_teammate_task_tab_status(
    db: &Db,
    workspace_id: &str,
    teammate_id: &str,
) -> Result<TeammateTaskTabStatus> {
    Ok(sqlx::query_as(
        "INSERT INTO teammate_task_tab_status (id, workspace_id, teammate_id) VALUES ($1, $2, $3) RETURNING *",
    )
    .bind(TeammateTaskTabStatus::new_id())
    .bind(workspace_id)
    .bind(teammate_id)
    .fetch_one(db)
    .await?)
}

pub async fn update_teammate_task_tab_status(
    db: &Db,
    id: &str,
    workspace_id: Option<&str>,
    teammate_id: Option<&str>,
    status_code: Option<&str>,
) -> Result<TeammateTaskTabStatus> {
    let row = sqlx::query_as(
        "UPDATE teammate_task_tab_status SET workspace_id = COALESCE($2, workspace_id), \
         teammate_id = COALESCE($3, teammate_id), status_code = COALESCE($4, status_code), updated_at = now() \
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(workspace_id)
    .bind(teammate_id)
    .bind(status_code)
    .fetch_optional(db)
    .await?;
    row.map_or_else(not_found("teammate_task_tab_status", id), Ok)
}
