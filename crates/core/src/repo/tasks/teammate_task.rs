//! Tasks in a teammate's My Tasks.

use crate::{Error, Result, db::Db, id::Prefixed, models};

use super::{insert_blank_task, insert_first_feed};

/// `createTeammateTask`: a new blank task assigned to and created by the
/// teammate, its first feed entry, and its place in the given section.
pub async fn create_teammate_task(
    db: &Db,
    teammate_id: &str,
    teammate_task_section_id: &str,
    workspace_id: &str,
    task_parent_id: Option<&str>,
) -> Result<models::TeammateTask> {
    let mut tx = db.begin().await?;
    let task = insert_blank_task(&mut tx, teammate_id, Some(teammate_id), task_parent_id).await?;
    insert_first_feed(&mut tx, &task.id, teammate_id).await?;
    let row = sqlx::query_as(
        r#"INSERT INTO teammate_tasks (id, teammate_id, teammate_task_section_id, workspace_id, task_id)
           VALUES ($1, $2, $3, $4, $5) RETURNING *"#,
    )
    .bind(models::TeammateTask::new_id())
    .bind(teammate_id)
    .bind(teammate_task_section_id)
    .bind(workspace_id)
    .bind(&task.id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// `updateTeammateTask`. The input always carries `workspaceId`, so it is
/// always written. A row moved to another section goes to its end
/// (`moveTeammateTask` places it precisely).
pub async fn update_teammate_task(
    db: &Db,
    id: &str,
    task_id: Option<&str>,
    teammate_id: Option<&str>,
    teammate_task_section_id: Option<&str>,
    workspace_id: &str,
) -> Result<models::TeammateTask> {
    let mut tx = db.begin().await?;
    let row = sqlx::query_as(
        r#"UPDATE teammate_tasks SET
             task_id = COALESCE($2, task_id),
             teammate_id = COALESCE($3, teammate_id),
             teammate_task_section_id = COALESCE($4, teammate_task_section_id),
             position = CASE WHEN $4 IS NULL OR $4 = teammate_task_section_id THEN position
                        ELSE (SELECT COALESCE(MAX(o.position), 0) + 1 FROM teammate_tasks o
                              WHERE o.teammate_task_section_id = $4) END,
             workspace_id = $5,
             updated_at = now()
           WHERE id = $1 RETURNING *"#,
    )
    .bind(id)
    .bind(task_id)
    .bind(teammate_id)
    .bind(teammate_task_section_id)
    .bind(workspace_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| Error::NotFound(format!("teammate_tasks {id}")))?;
    tx.commit().await?;
    Ok(row)
}

/// `deleteTeammateTask`: returns the removed row.
pub async fn delete_teammate_task(db: &Db, id: &str) -> Result<models::TeammateTask> {
    let mut tx = db.begin().await?;
    let row = sqlx::query_as("DELETE FROM teammate_tasks WHERE id = $1 RETURNING *")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("teammate_tasks {id}")))?;
    tx.commit().await?;
    Ok(row)
}

/// `tasksDueSoon`: the teammate's tasks in the workspace due between the start
/// of today and the end of the day five days from now, in a fixed
/// `Asia/Tokyo` time zone.
pub async fn tasks_due_soon(
    db: &Db,
    workspace_id: &str,
    teammate_id: &str,
) -> Result<Vec<models::TeammateTask>> {
    Ok(sqlx::query_as(
        r#"SELECT tt.* FROM teammate_tasks tt
           JOIN tasks t ON t.id = tt.task_id
           JOIN teammate_task_sections s ON s.id = tt.teammate_task_section_id
           WHERE tt.teammate_id = $1
             AND s.workspace_id = $2
             AND t.due_date >= (date_trunc('day', now() AT TIME ZONE 'Asia/Tokyo') AT TIME ZONE 'Asia/Tokyo')
             AND t.due_date <= ((date_trunc('day', now() AT TIME ZONE 'Asia/Tokyo')
                                 + interval '5 days 23 hours 59 minutes 59 seconds') AT TIME ZONE 'Asia/Tokyo')
           ORDER BY tt.id"#,
    )
    .bind(teammate_id)
    .bind(workspace_id)
    .fetch_all(db)
    .await?)
}
