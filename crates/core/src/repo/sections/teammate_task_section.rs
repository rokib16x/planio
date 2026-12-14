//! My Tasks sections.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use super::{find_in, fk_invalid, task_trash};
use crate::repo::ordering;
use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{TeammateTask, TeammateTaskSection},
};

const TABLE: &str = "teammate_task_sections";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeletedAndKeptTasks {
    pub teammate_task_section: TeammateTaskSection,
    pub kept_teammate_task_section: TeammateTaskSection,
    pub teammate_task_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeletedAndDeletedTasks {
    pub teammate_task_section: TeammateTaskSection,
    pub teammate_task_ids: Vec<String>,
    pub task_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndeletedAndKeptTasks {
    pub teammate_task_section: TeammateTaskSection,
    pub teammate_task_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndeletedAndDeletedTasks {
    pub teammate_task_section: TeammateTaskSection,
    pub teammate_tasks: Vec<TeammateTask>,
}

/// Fields of a section being restored (`Undelete*Input`).
#[derive(Debug, Clone)]
pub struct Restore {
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub teammate_id: String,
    pub workspace_id: String,
}

/// A new, unnamed, unassigned section (`Create`).
pub async fn create(db: &Db, teammate_id: &str, workspace_id: &str) -> Result<TeammateTaskSection> {
    Ok(sqlx::query_as(
        "INSERT INTO teammate_task_sections (id, name, assigned, teammate_id, workspace_id) \
         VALUES ($1, '', false, $2, $3) RETURNING *",
    )
    .bind(TeammateTaskSection::new_id())
    .bind(teammate_id)
    .bind(workspace_id)
    .fetch_one(db)
    .await?)
}

pub async fn update(
    db: &Db,
    id: &str,
    name: Option<&str>,
    teammate_id: Option<&str>,
    workspace_id: Option<&str>,
) -> Result<TeammateTaskSection> {
    sqlx::query_as(
        "UPDATE teammate_task_sections SET name = COALESCE($2, name), \
         teammate_id = COALESCE($3, teammate_id), workspace_id = COALESCE($4, workspace_id), \
         updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(name)
    .bind(teammate_id)
    .bind(workspace_id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("{TABLE} {id}")))
}

/// Delete an (empty) section. Fails with `Invalid` if tasks still reference it.
pub async fn delete(db: &Db, id: &str) -> Result<TeammateTaskSection> {
    let mut tx = db.begin().await?;
    let deleted: TeammateTaskSection = find_in(&mut tx, TABLE, id).await?;
    sqlx::query("DELETE FROM teammate_task_sections WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| fk_invalid(e, "the section still has tasks"))?;
    tx.commit().await?;
    Ok(deleted)
}

/// Move the section's tasks to the teammate's "Recently assigned" section
/// (`assigned = true`) and delete it.
pub async fn delete_and_keep_tasks(db: &Db, id: &str) -> Result<DeletedAndKeptTasks> {
    let mut tx = db.begin().await?;
    let deleted: TeammateTaskSection = find_in(&mut tx, TABLE, id).await?;
    let task_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM teammate_tasks WHERE teammate_task_section_id = $1 ORDER BY id",
    )
    .bind(&deleted.id)
    .fetch_all(&mut *tx)
    .await?;
    let mut kept: Vec<TeammateTaskSection> = sqlx::query_as(
        "SELECT * FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = $2 AND assigned \
         ORDER BY id LIMIT 2",
    )
    .bind(&deleted.teammate_id)
    .bind(&deleted.workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    if kept.len() != 1 {
        return Err(Error::NotFound(format!(
            "assigned teammate_task_section for teammate {} in workspace {}",
            deleted.teammate_id, deleted.workspace_id
        )));
    }
    let kept = kept.remove(0);
    if kept.id == deleted.id {
        return Err(Error::Invalid(
            "the default section cannot be deleted".into(),
        ));
    }
    move_tasks(&mut tx, &task_ids, &kept.id).await?;
    sqlx::query("DELETE FROM teammate_task_sections WHERE id = $1")
        .bind(&deleted.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(DeletedAndKeptTasks {
        teammate_task_section: deleted,
        kept_teammate_task_section: kept,
        teammate_task_ids: task_ids,
    })
}

/// Trash the section's tasks and delete it.
pub async fn delete_and_delete_tasks(
    db: &Db,
    id: &str,
    workspace_id: &str,
) -> Result<DeletedAndDeletedTasks> {
    let mut tx = db.begin().await?;
    let deleted: TeammateTaskSection = find_in(&mut tx, TABLE, id).await?;
    let task_ids: Vec<String> = sqlx::query_scalar(
        "SELECT task_id FROM teammate_tasks WHERE teammate_task_section_id = $1 ORDER BY id",
    )
    .bind(&deleted.id)
    .fetch_all(&mut *tx)
    .await?;
    let trashed = task_trash::delete_all(&mut tx, &task_ids, workspace_id).await?;
    sqlx::query("DELETE FROM teammate_task_sections WHERE id = $1")
        .bind(&deleted.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    // Both lists come from the trashed teammate tasks.
    let (teammate_task_ids, task_ids) = trashed
        .teammate_tasks
        .into_iter()
        .map(|t| (t.id, t.task_id))
        .unzip();
    Ok(DeletedAndDeletedTasks {
        teammate_task_section: deleted,
        teammate_task_ids,
        task_ids,
    })
}

/// Recreate a section deleted with "keep tasks" and move the kept tasks back.
pub async fn undelete_and_keep_tasks(
    db: &Db,
    restore: &Restore,
    kept_teammate_task_ids: &[String],
) -> Result<UndeletedAndKeptTasks> {
    let mut tx = db.begin().await?;
    let section = insert_restored(&mut tx, restore).await?;
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM teammate_tasks WHERE id = ANY($1) ORDER BY id")
            .bind(kept_teammate_task_ids)
            .fetch_all(&mut *tx)
            .await?;
    move_tasks(&mut tx, &ids, &section.id).await?;
    tx.commit().await?;
    Ok(UndeletedAndKeptTasks {
        teammate_task_section: section,
        teammate_task_ids: ids,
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
        teammate_section: Some((&section.id, &restore.teammate_id, &restore.workspace_id)),
        project_section: None,
    };
    let restored = task_trash::undelete_all(&mut tx, &task_ids, target).await?;
    tx.commit().await?;
    Ok(UndeletedAndDeletedTasks {
        teammate_task_section: section,
        teammate_tasks: restored.teammate_tasks,
    })
}

async fn insert_restored(conn: &mut PgConnection, r: &Restore) -> Result<TeammateTaskSection> {
    let position = ordering::restored_position(
        &mut *conn,
        ordering::List::TeammateTaskSections,
        &[&r.teammate_id, &r.workspace_id],
        r.created_at,
    )
    .await?;
    Ok(sqlx::query_as(
        "INSERT INTO teammate_task_sections (id, name, assigned, teammate_id, workspace_id, created_at, updated_at, position) \
         VALUES ($1, $2, false, $3, $4, $5, $6, $7) RETURNING *",
    )
    .bind(TeammateTaskSection::new_id())
    .bind(&r.name)
    .bind(&r.teammate_id)
    .bind(&r.workspace_id)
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
        r#"UPDATE teammate_tasks AS x SET teammate_task_section_id = $2, position = base.m + r.n, updated_at = now()
           FROM (SELECT id, row_number() OVER (ORDER BY position, created_at, id) AS n
                 FROM teammate_tasks WHERE id = ANY($1)) AS r,
                (SELECT COALESCE(MAX(position), 0) AS m FROM teammate_tasks
                 WHERE teammate_task_section_id = $2 AND NOT (id = ANY($1))) AS base
           WHERE x.id = r.id"#,
    )
    .bind(ids)
        .bind(section_id)
        .execute(conn)
        .await?;
    Ok(())
}
