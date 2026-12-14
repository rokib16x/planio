//! Project sections.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use super::{find_in, fk_invalid, task_trash};
use crate::repo::ordering;
use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{ProjectTask, ProjectTaskSection},
};

const TABLE: &str = "project_task_sections";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeletedAndKeptTasks {
    pub project_task_section: ProjectTaskSection,
    pub kept_project_task_section: ProjectTaskSection,
    pub project_task_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeletedAndDeletedTasks {
    pub project_task_section: ProjectTaskSection,
    pub project_task_ids: Vec<String>,
    pub task_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndeletedAndKeptTasks {
    pub project_task_section: ProjectTaskSection,
    pub project_task_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndeletedAndDeletedTasks {
    pub project_task_section: ProjectTaskSection,
    pub project_tasks: Vec<ProjectTask>,
}

/// Fields of a section being restored (`Undelete*Input`).
#[derive(Debug, Clone)]
pub struct Restore {
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub project_id: String,
}

/// A new, unnamed section (`Create`).
pub async fn create(db: &Db, project_id: &str) -> Result<ProjectTaskSection> {
    Ok(sqlx::query_as(
        "INSERT INTO project_task_sections (id, name, project_id) VALUES ($1, '', $2) RETURNING *",
    )
    .bind(ProjectTaskSection::new_id())
    .bind(project_id)
    .fetch_one(db)
    .await?)
}

pub async fn update(
    db: &Db,
    id: &str,
    name: Option<&str>,
    project_id: Option<&str>,
) -> Result<ProjectTaskSection> {
    sqlx::query_as(
        "UPDATE project_task_sections SET name = COALESCE($2, name), project_id = COALESCE($3, project_id), \
         updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(name)
    .bind(project_id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("{TABLE} {id}")))
}

/// The project a task belongs to. `None` when the task is in no project; an
/// error when it is in several.
pub async fn project_of_task(db: &Db, task_id: &str) -> Result<Option<String>> {
    let mut projects: Vec<String> = sqlx::query_scalar(
        "SELECT project_id FROM project_tasks WHERE task_id = $1 ORDER BY id LIMIT 2",
    )
    .bind(task_id)
    .fetch_all(db)
    .await?;
    match projects.len() {
        0 => Ok(None),
        1 => Ok(projects.pop()),
        _ => Err(Error::Invalid(format!(
            "task {task_id} belongs to several projects"
        ))),
    }
}

/// Delete an (empty) section. Fails with `Invalid` if tasks still reference it.
pub async fn delete(db: &Db, id: &str) -> Result<ProjectTaskSection> {
    let mut tx = db.begin().await?;
    let deleted: ProjectTaskSection = find_in(&mut tx, TABLE, id).await?;
    sqlx::query("DELETE FROM project_task_sections WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| fk_invalid(e, "the section still has tasks"))?;
    tx.commit().await?;
    Ok(deleted)
}

/// Move the section's tasks to the project's first section and delete it.
pub async fn delete_and_keep_tasks(db: &Db, id: &str) -> Result<DeletedAndKeptTasks> {
    let mut tx = db.begin().await?;
    let deleted: ProjectTaskSection = find_in(&mut tx, TABLE, id).await?;
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM project_tasks WHERE project_task_section_id = $1 ORDER BY id",
    )
    .bind(&deleted.id)
    .fetch_all(&mut *tx)
    .await?;
    // Take the project's first section other than the one being deleted.
    let kept: ProjectTaskSection = sqlx::query_as(
        "SELECT * FROM project_task_sections WHERE project_id = $1 AND id <> $2 ORDER BY id LIMIT 1",
    )
    .bind(&deleted.project_id)
    .bind(&deleted.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::Invalid("the last section of a project cannot be deleted".into()))?;
    move_tasks(&mut tx, &ids, &kept.id).await?;
    sqlx::query("DELETE FROM project_task_sections WHERE id = $1")
        .bind(&deleted.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(DeletedAndKeptTasks {
        project_task_section: deleted,
        kept_project_task_section: kept,
        project_task_ids: ids,
    })
}

/// Trash the section's tasks and delete it.
pub async fn delete_and_delete_tasks(
    db: &Db,
    id: &str,
    workspace_id: &str,
) -> Result<DeletedAndDeletedTasks> {
    let mut tx = db.begin().await?;
    let deleted: ProjectTaskSection = find_in(&mut tx, TABLE, id).await?;
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, task_id FROM project_tasks WHERE project_task_section_id = $1 ORDER BY id",
    )
    .bind(&deleted.id)
    .fetch_all(&mut *tx)
    .await?;
    let (project_task_ids, task_ids): (Vec<String>, Vec<String>) = rows.into_iter().unzip();
    task_trash::delete_all(&mut tx, &task_ids, workspace_id).await?;
    sqlx::query("DELETE FROM project_task_sections WHERE id = $1")
        .bind(&deleted.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(DeletedAndDeletedTasks {
        project_task_section: deleted,
        project_task_ids,
        task_ids,
    })
}

/// Recreate a section deleted with "keep tasks" and move the kept tasks back.
pub async fn undelete_and_keep_tasks(
    db: &Db,
    restore: &Restore,
    kept_project_task_ids: &[String],
) -> Result<UndeletedAndKeptTasks> {
    let mut tx = db.begin().await?;
    let section = insert_restored(&mut tx, restore).await?;
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM project_tasks WHERE id = ANY($1) ORDER BY id")
            .bind(kept_project_task_ids)
            .fetch_all(&mut *tx)
            .await?;
    move_tasks(&mut tx, &ids, &section.id).await?;
    tx.commit().await?;
    Ok(UndeletedAndKeptTasks {
        project_task_section: section,
        project_task_ids: ids,
    })
}

/// Recreate a section deleted with "delete tasks" and restore its tasks from
/// the trash into it.
pub async fn undelete_and_delete_tasks(
    db: &Db,
    restore: &Restore,
    deleted_task_ids: &[String],
) -> Result<UndeletedAndDeletedTasks> {
    let mut tx = db.begin().await?;
    let section = insert_restored(&mut tx, restore).await?;
    let task_ids: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT task_id FROM deleted_tasks WHERE task_id = ANY($1) ORDER BY task_id",
    )
    .bind(deleted_task_ids)
    .fetch_all(&mut *tx)
    .await?;
    if task_ids.is_empty() {
        return Err(Error::NotFound(format!(
            "deleted_tasks {deleted_task_ids:?}"
        )));
    }
    let target = task_trash::Target {
        teammate_section: None,
        project_section: Some((&section.id, &restore.project_id)),
    };
    let restored = task_trash::undelete_all(&mut tx, &task_ids, target).await?;
    tx.commit().await?;
    Ok(UndeletedAndDeletedTasks {
        project_task_section: section,
        project_tasks: restored.project_tasks,
    })
}

async fn insert_restored(conn: &mut PgConnection, r: &Restore) -> Result<ProjectTaskSection> {
    let position = ordering::restored_position(
        &mut *conn,
        ordering::List::ProjectTaskSections,
        &[&r.project_id],
        r.created_at,
    )
    .await?;
    Ok(sqlx::query_as(
        "INSERT INTO project_task_sections (id, name, project_id, created_at, updated_at, position) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING *",
    )
    .bind(ProjectTaskSection::new_id())
    .bind(&r.name)
    .bind(&r.project_id)
    .bind(r.created_at)
    .bind(r.updated_at)
    .bind(position)
    .fetch_one(conn)
    .await?)
}

/// Move the rows to `section_id` and bump `updated_at`.
async fn move_tasks(conn: &mut PgConnection, ids: &[String], section_id: &str) -> Result<()> {
    // Appended to the end of the target section, keeping their order.
    sqlx::query(
        r#"UPDATE project_tasks AS x SET project_task_section_id = $2, position = base.m + r.n, updated_at = now()
           FROM (SELECT id, row_number() OVER (ORDER BY position, created_at, id) AS n
                 FROM project_tasks WHERE id = ANY($1)) AS r,
                (SELECT COALESCE(MAX(position), 0) AS m FROM project_tasks
                 WHERE project_task_section_id = $2 AND NOT (id = ANY($1))) AS base
           WHERE x.id = r.id"#,
    )
    .bind(ids)
        .bind(section_id)
        .execute(conn)
        .await?;
    Ok(())
}
