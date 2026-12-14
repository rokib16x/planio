//! Tasks placed in a project.

use crate::{Error, Result, db::Db, id::Prefixed, models};

use super::{insert_blank_task, insert_first_feed};

/// `createProjectTask`: a new blank task, its first feed entry, and its place
/// in the given project section.
pub async fn create_project_task(
    db: &Db,
    project_id: &str,
    project_task_section_id: &str,
    created_by: &str,
    task_parent_id: Option<&str>,
) -> Result<models::ProjectTask> {
    let mut tx = db.begin().await?;
    let task = insert_blank_task(&mut tx, created_by, None, task_parent_id).await?;
    insert_first_feed(&mut tx, &task.id, created_by).await?;
    let row = sqlx::query_as(
        r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id)
           VALUES ($1, $2, $3, $4) RETURNING *"#,
    )
    .bind(models::ProjectTask::new_id())
    .bind(project_id)
    .bind(project_task_section_id)
    .bind(&task.id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// `createProjectTaskByTaskId`: add an existing task to a project, at the end
/// of the project's first (top) section.
pub async fn create_project_task_by_task_id(
    db: &Db,
    project_id: &str,
    task_id: &str,
) -> Result<models::ProjectTask> {
    let mut tx = db.begin().await?;
    let section_id: String = sqlx::query_scalar(
        "SELECT id FROM project_task_sections WHERE project_id = $1 ORDER BY position, created_at, id LIMIT 1",
    )
    .bind(project_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("project_task_sections of project {project_id}")))?;
    let row = sqlx::query_as(
        r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id)
           VALUES ($1, $2, $3, $4) RETURNING *"#,
    )
    .bind(models::ProjectTask::new_id())
    .bind(project_id)
    .bind(&section_id)
    .bind(task_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// `updateProjectTask`. A row moved to another section goes to its end
/// (`moveProjectTask` places it precisely).
pub async fn update_project_task(
    db: &Db,
    id: &str,
    task_id: Option<&str>,
    project_id: Option<&str>,
    project_task_section_id: Option<&str>,
) -> Result<models::ProjectTask> {
    let mut tx = db.begin().await?;
    let row = sqlx::query_as(
        r#"UPDATE project_tasks SET
             task_id = COALESCE($2, task_id),
             project_id = COALESCE($3, project_id),
             project_task_section_id = COALESCE($4, project_task_section_id),
             position = CASE WHEN $4 IS NULL OR $4 = project_task_section_id THEN position
                        ELSE (SELECT COALESCE(MAX(o.position), 0) + 1 FROM project_tasks o
                              WHERE o.project_task_section_id = $4) END,
             updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(task_id)
    .bind(project_id)
    .bind(project_task_section_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("project_tasks {id}")))?;
    tx.commit().await?;
    Ok(row)
}

/// `deleteProjectTask`: returns the removed row.
pub async fn delete_project_task(db: &Db, id: &str) -> Result<models::ProjectTask> {
    let mut tx = db.begin().await?;
    let row = sqlx::query_as("DELETE FROM project_tasks WHERE id = $1 RETURNING *")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("project_tasks {id}")))?;
    tx.commit().await?;
    Ok(row)
}
