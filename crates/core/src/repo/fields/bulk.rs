//! Bulk task actions (the list/board multi-select bar and the MCP
//! `bulk_update_tasks` tool).
//!
//! Every task is checked first (the viewer belongs to the workspace, may see
//! the task and change it); if any check fails nothing changes. The changes
//! then run in one transaction. Moves append the tasks to the end of the
//! target section in the order given. Deletes go to the trash like
//! `deleteTask` and [`undelete_tasks`] restores the whole batch (Undo).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{self, fields::FieldValue},
    repo::{
        planning::{project_write_access, task_write_access},
        tasks::{detach_tasks, insert_deleted_task, undelete_task_in},
        util::ensure_member,
    },
};

/// Most tasks one bulk action may change.
pub const MAX_BULK_TASKS: usize = 500;

/// What to do with every selected task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BulkAction {
    /// Assign (or unassign with `None`); the task moves to the assignee's
    /// "Recently assigned" My Tasks section.
    Assign {
        assignee_id: Option<String>,
    },
    /// Set (or clear) the due date; the due time is cleared.
    SetDueDate {
        due_date: Option<DateTime<Utc>>,
    },
    /// Set (or clear, with an empty value) a custom field.
    SetFieldValue {
        field_id: String,
        value: FieldValue,
    },
    AddTags {
        tag_ids: Vec<String>,
    },
    RemoveTags {
        tag_ids: Vec<String>,
    },
    /// Move to a section: a project section (tasks not in that project are
    /// added to it, and removed from `from_project_id` when given: "move to
    /// project") or one of the viewer's My Tasks sections.
    Move {
        section_id: String,
        from_project_id: Option<String>,
    },
    SetCompleted {
        completed: bool,
    },
    SetPriority {
        priority_id: Option<String>,
    },
    /// A copy of each task right after it (name, description, dates,
    /// priority, kind, assignee, tags, custom fields, projects).
    Duplicate,
    /// Move to the trash (see [`undelete_tasks`]).
    Delete,
}

/// What changed, for the response and the one broadcast of the batch.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkResult {
    /// Tasks to re-read (changed and created ones).
    pub task_ids: Vec<String>,
    /// Copies made by `Duplicate`.
    pub created_task_ids: Vec<String>,
    /// Tasks moved to the trash by `Delete`.
    pub deleted_task_ids: Vec<String>,
    pub removed_teammate_task_ids: Vec<String>,
    pub removed_project_task_ids: Vec<String>,
}

/// Validate the task list: 1..=MAX, no duplicates (order kept).
fn task_list(ids: &[String]) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        if !out.contains(id) {
            out.push(id.clone());
        }
    }
    if out.is_empty() {
        return Err(Error::Invalid("select at least one task".into()));
    }
    if out.len() > MAX_BULK_TASKS {
        return Err(Error::Invalid(format!(
            "at most {MAX_BULK_TASKS} tasks can be changed at once"
        )));
    }
    Ok(out)
}

/// Apply `action` to every task (see the module docs).
pub async fn bulk_update(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    task_ids: &[String],
    action: &BulkAction,
) -> Result<BulkResult> {
    let ids = task_list(task_ids)?;
    ensure_member(db, viewer, workspace_id).await?;
    for id in &ids {
        task_write_access(db, viewer, id, workspace_id).await?;
    }
    // Action-level checks that need the database but not the transaction.
    match action {
        BulkAction::Assign {
            assignee_id: Some(a),
        } => ensure_member(db, a, workspace_id)
            .await
            .map_err(|_| Error::Invalid("the assignee must be a member of the workspace".into()))?,
        BulkAction::SetFieldValue { field_id, .. } => {
            let f = super::defs::visible_field(db, viewer, field_id).await?;
            if f.row.workspace_id != workspace_id {
                return Err(Error::NotFound(format!("custom_fields {field_id}")));
            }
        }
        BulkAction::AddTags { tag_ids } | BulkAction::RemoveTags { tag_ids } => {
            let n: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM tags WHERE id = ANY($1) AND workspace_id = $2",
            )
            .bind(tag_ids)
            .bind(workspace_id)
            .fetch_one(db)
            .await?;
            let mut unique = tag_ids.clone();
            unique.sort();
            unique.dedup();
            if n as usize != unique.len() || unique.is_empty() {
                return Err(Error::Invalid("unknown tags".into()));
            }
        }
        BulkAction::SetPriority {
            priority_id: Some(p),
        } => {
            let ok: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM task_priorities WHERE id = $1)")
                    .bind(p)
                    .fetch_one(db)
                    .await?;
            if !ok {
                return Err(Error::Invalid(format!("unknown priority {p}")));
            }
        }
        BulkAction::Move {
            section_id,
            from_project_id,
        } => {
            if let Some(project) = project_of_section(db, section_id).await? {
                let ws = project_write_access(db, viewer, &project).await?;
                if ws != workspace_id {
                    return Err(Error::Forbidden);
                }
                if let Some(from) = from_project_id
                    && from != &project
                {
                    project_write_access(db, viewer, from).await?;
                }
            } else {
                let mine: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM teammate_task_sections WHERE id = $1 AND teammate_id = $2 AND workspace_id = $3)",
                )
                .bind(section_id)
                .bind(viewer)
                .bind(workspace_id)
                .fetch_one(db)
                .await?;
                if !mine {
                    return Err(Error::NotFound(format!("section {section_id}")));
                }
            }
        }
        _ => {}
    }

    let mut tx = db.begin().await?;
    let mut res = BulkResult {
        task_ids: ids.clone(),
        ..Default::default()
    };
    match action {
        BulkAction::Assign { assignee_id } => {
            assign(
                &mut tx,
                &ids,
                assignee_id.as_deref(),
                workspace_id,
                &mut res,
            )
            .await?
        }
        BulkAction::SetDueDate { due_date } => {
            sqlx::query(
                "UPDATE tasks SET due_date = $2, due_time = NULL, updated_at = now() WHERE id = ANY($1)",
            )
            .bind(&ids)
            .bind(due_date)
            .execute(&mut *tx)
            .await?;
        }
        BulkAction::SetFieldValue { field_id, value } => {
            for id in &ids {
                super::values::set_field_value(&mut tx, id, field_id, value, Some(viewer)).await?;
            }
        }
        BulkAction::AddTags { tag_ids } => {
            for id in &ids {
                for tag in tag_ids {
                    sqlx::query(
                        r#"INSERT INTO task_tags (id, tag_id, task_id)
                           SELECT $1, $2, $3 WHERE NOT EXISTS
                             (SELECT 1 FROM task_tags WHERE tag_id = $2 AND task_id = $3)"#,
                    )
                    .bind(models::TaskTag::new_id())
                    .bind(tag)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }
        BulkAction::RemoveTags { tag_ids } => {
            sqlx::query("DELETE FROM task_tags WHERE task_id = ANY($1) AND tag_id = ANY($2)")
                .bind(&ids)
                .bind(tag_ids)
                .execute(&mut *tx)
                .await?;
        }
        BulkAction::Move {
            section_id,
            from_project_id,
        } => {
            move_tasks(
                &mut tx,
                viewer,
                &ids,
                section_id,
                from_project_id.as_deref(),
                &mut res,
            )
            .await?
        }
        BulkAction::SetCompleted { completed } => {
            sqlx::query(
                r#"UPDATE tasks SET completed = $2,
                     completed_at = CASE WHEN $2 THEN COALESCE(completed_at, now()) END,
                     is_new = false, updated_at = now()
                   WHERE id = ANY($1) AND completed IS DISTINCT FROM $2"#,
            )
            .bind(&ids)
            .bind(completed)
            .execute(&mut *tx)
            .await?;
        }
        BulkAction::SetPriority { priority_id } => {
            sqlx::query(
                "UPDATE tasks SET task_priority_id = $2, updated_at = now() WHERE id = ANY($1)",
            )
            .bind(&ids)
            .bind(priority_id)
            .execute(&mut *tx)
            .await?;
        }
        BulkAction::Duplicate => {
            for id in &ids {
                let copy = duplicate(&mut tx, viewer, id).await?;
                res.created_task_ids.push(copy.clone());
                res.task_ids.push(copy);
            }
        }
        BulkAction::Delete => {
            let removed = detach_tasks(&mut tx, &ids, |_| true).await?;
            for id in &ids {
                insert_deleted_task(&mut tx, id, workspace_id).await?;
            }
            res.removed_teammate_task_ids =
                removed.teammate_tasks.into_iter().map(|t| t.id).collect();
            res.removed_project_task_ids =
                removed.project_tasks.into_iter().map(|t| t.id).collect();
            res.deleted_task_ids = ids.clone();
        }
    }
    tx.commit().await?;
    Ok(res)
}

/// Undo of a bulk delete: every task back where it was, in one transaction.
pub async fn undelete_tasks(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    task_ids: &[String],
) -> Result<BulkResult> {
    let ids = task_list(task_ids)?;
    ensure_member(db, viewer, workspace_id).await?;
    for id in &ids {
        let ws: Option<String> =
            sqlx::query_scalar("SELECT workspace_id FROM deleted_tasks WHERE task_id = $1 LIMIT 1")
                .bind(id)
                .fetch_optional(db)
                .await?;
        match ws {
            Some(w) if w == workspace_id => {}
            _ => return Err(Error::NotFound(format!("deleted task {id}"))),
        }
        crate::repo::planning::ensure_task_visible(db, viewer, id).await?;
    }
    let mut tx = db.begin().await?;
    for id in &ids {
        undelete_task_in(&mut tx, id).await?;
    }
    tx.commit().await?;
    Ok(BulkResult {
        task_ids: ids,
        ..Default::default()
    })
}

/// The project of a project section (`None` when it isn't one).
async fn project_of_section(db: &Db, section_id: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT project_id FROM project_task_sections WHERE id = $1")
            .bind(section_id)
            .fetch_optional(db)
            .await?,
    )
}

async fn assign(
    tx: &mut PgConnection,
    ids: &[String],
    assignee: Option<&str>,
    workspace_id: &str,
    res: &mut BulkResult,
) -> Result<()> {
    let section: Option<String> = match assignee {
        Some(a) => Some(
            sqlx::query_scalar(
                r#"SELECT id FROM teammate_task_sections
                   WHERE teammate_id = $1 AND workspace_id = $2 AND assigned ORDER BY created_at, id LIMIT 1"#,
            )
            .bind(a)
            .bind(workspace_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| Error::NotFound(format!("assigned section of teammate {a}")))?,
        ),
        None => None,
    };
    for id in ids {
        let current: Option<String> =
            sqlx::query_scalar("SELECT assignee_id FROM tasks WHERE id = $1 FOR UPDATE")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if current.as_deref() == assignee {
            continue;
        }
        sqlx::query("UPDATE tasks SET assignee_id = $2, updated_at = now() WHERE id = $1")
            .bind(id)
            .bind(assignee)
            .execute(&mut *tx)
            .await?;
        let removed: Vec<String> =
            sqlx::query_scalar("DELETE FROM teammate_tasks WHERE task_id = $1 RETURNING id")
                .bind(id)
                .fetch_all(&mut *tx)
                .await?;
        res.removed_teammate_task_ids.extend(removed);
        if let (Some(a), Some(s)) = (assignee, &section) {
            sqlx::query(
                r#"INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id)
                   VALUES ($1, $2, $3, $4, $5)"#,
            )
            .bind(models::TeammateTask::new_id())
            .bind(id)
            .bind(a)
            .bind(s)
            .bind(workspace_id)
            .execute(&mut *tx)
            .await?;
        }
    }
    Ok(())
}

async fn move_tasks(
    tx: &mut PgConnection,
    viewer: &str,
    ids: &[String],
    section_id: &str,
    from_project: Option<&str>,
    res: &mut BulkResult,
) -> Result<()> {
    let project: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM project_task_sections WHERE id = $1")
            .bind(section_id)
            .fetch_optional(&mut *tx)
            .await?;
    match project {
        Some(project) => {
            let mut next: f64 = sqlx::query_scalar(
                "SELECT COALESCE(max(position), 0) FROM project_tasks WHERE project_task_section_id = $1",
            )
            .bind(section_id)
            .fetch_one(&mut *tx)
            .await?;
            for id in ids {
                next += 1.0;
                let updated = sqlx::query(
                    r#"UPDATE project_tasks SET project_task_section_id = $3, position = $4, updated_at = now()
                       WHERE task_id = $1 AND project_id = $2"#,
                )
                .bind(id)
                .bind(&project)
                .bind(section_id)
                .bind(next)
                .execute(&mut *tx)
                .await?;
                if updated.rows_affected() == 0 {
                    sqlx::query(
                        r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id, position)
                           VALUES ($1, $2, $3, $4, $5)"#,
                    )
                    .bind(models::ProjectTask::new_id())
                    .bind(&project)
                    .bind(section_id)
                    .bind(id)
                    .bind(next)
                    .execute(&mut *tx)
                    .await?;
                }
                if let Some(from) = from_project.filter(|f| *f != project) {
                    let removed: Vec<String> = sqlx::query_scalar(
                        "DELETE FROM project_tasks WHERE task_id = $1 AND project_id = $2 RETURNING id",
                    )
                    .bind(id)
                    .bind(from)
                    .fetch_all(&mut *tx)
                    .await?;
                    res.removed_project_task_ids.extend(removed);
                }
            }
        }
        None => {
            let mut next: f64 = sqlx::query_scalar(
                "SELECT COALESCE(max(position), 0) FROM teammate_tasks WHERE teammate_task_section_id = $1",
            )
            .bind(section_id)
            .fetch_one(&mut *tx)
            .await?;
            for id in ids {
                next += 1.0;
                let updated = sqlx::query(
                    r#"UPDATE teammate_tasks SET teammate_task_section_id = $3, position = $4, updated_at = now()
                       WHERE task_id = $1 AND teammate_id = $2"#,
                )
                .bind(id)
                .bind(viewer)
                .bind(section_id)
                .bind(next)
                .execute(&mut *tx)
                .await?;
                if updated.rows_affected() == 0 {
                    return Err(Error::Invalid(format!("task {id} is not in your My Tasks")));
                }
            }
        }
    }
    Ok(())
}

/// Copy one task right after itself (see [`BulkAction::Duplicate`]).
async fn duplicate(tx: &mut PgConnection, viewer: &str, id: &str) -> Result<String> {
    let src: models::Task = sqlx::query_as("SELECT * FROM tasks WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    let copy = models::Task::new_id();
    sqlx::query(
        r#"INSERT INTO tasks (id, created_by, name, description, task_parent_id, task_priority_id,
                              due_date, due_time, start_date, task_kind, assignee_id, position)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11,
                   CASE WHEN $5::varchar IS NULL THEN NULL ELSE $12 + 0.5 END)"#,
    )
    .bind(&copy)
    .bind(viewer)
    .bind(&src.name)
    .bind(&src.description)
    .bind(&src.task_parent_id)
    .bind(&src.task_priority_id)
    .bind(src.due_date)
    .bind(src.due_time)
    .bind(src.start_date)
    .bind(&src.task_kind)
    .bind(&src.assignee_id)
    .bind(src.position)
    .execute(&mut *tx)
    .await?;
    crate::repo::tasks::insert_first_feed(tx, &copy, viewer).await?;
    crate::repo::planning::projects::copy_tags(tx, &src.id, &copy).await?;
    super::io::copy_values(tx, &src.id, &copy, None).await?;
    // Right after the original wherever it is placed.
    let placements: Vec<models::ProjectTask> =
        sqlx::query_as("SELECT * FROM project_tasks WHERE task_id = $1 ORDER BY id")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    for p in placements {
        let next: Option<f64> = sqlx::query_scalar(
            "SELECT MIN(position) FROM project_tasks WHERE project_task_section_id = $1 AND position > $2",
        )
        .bind(&p.project_task_section_id)
        .bind(p.position)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query(
            r#"INSERT INTO project_tasks (id, project_id, project_task_section_id, task_id, position)
               VALUES ($1, $2, $3, $4, $5)"#,
        )
        .bind(models::ProjectTask::new_id())
        .bind(&p.project_id)
        .bind(&p.project_task_section_id)
        .bind(&copy)
        .bind(next.map_or(p.position + 1.0, |n| (p.position + n) / 2.0))
        .execute(&mut *tx)
        .await?;
    }
    let mine: Vec<models::TeammateTask> =
        sqlx::query_as("SELECT * FROM teammate_tasks WHERE task_id = $1 ORDER BY id")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    for t in mine {
        let next: Option<f64> = sqlx::query_scalar(
            "SELECT MIN(position) FROM teammate_tasks WHERE teammate_task_section_id = $1 AND position > $2",
        )
        .bind(&t.teammate_task_section_id)
        .bind(t.position)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query(
            r#"INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id, position)
               VALUES ($1, $2, $3, $4, $5, $6)"#,
        )
        .bind(models::TeammateTask::new_id())
        .bind(&copy)
        .bind(&t.teammate_id)
        .bind(&t.teammate_task_section_id)
        .bind(&t.workspace_id)
        .bind(next.map_or(t.position + 1.0, |n| (t.position + n) / 2.0))
        .execute(&mut *tx)
        .await?;
    }
    Ok(copy)
}
