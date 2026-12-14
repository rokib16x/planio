//! Inbox: `activities` / `archivedActivities` and the activity tables.

use chrono::{DateTime, Utc};

use super::{Row, create, ensure_member, get, opt, update};
use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{
        ArchivedTaskActivity, ArchivedTaskActivityTask, ArchivedWorkspaceActivity,
        ArchivedWorkspaceActivityTask, TaskActivity, TaskActivityTask, WorkspaceActivity,
        WorkspaceActivityTask,
    },
    seed::util::V,
};

/// One Inbox entry (`Activity` / `ArchivedActivity`): an activity id, its
/// activity type code (`TASK` / `WORKSPACE`) and its `updated_at`.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivityEntry {
    pub id: String,
    pub kind: String,
    pub updated_at: DateTime<Utc>,
}

type EntryRow = (String, Option<String>, DateTime<Utc>);

fn entries(rows: Vec<EntryRow>) -> Vec<ActivityEntry> {
    rows.into_iter()
        .map(|(id, kind, updated_at)| ActivityEntry {
            id,
            kind: kind.unwrap_or_default(),
            updated_at,
        })
        .collect()
}

/// `activities(where: {workspaceId})`: the UNION of task activities and workspace
/// activities of the workspace that have at least one task, each LEFT JOINed
/// to its activity type, ordered by `updated_at` (then `id`, so the order is
/// stable). Members only.
pub async fn activities(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<ActivityEntry>> {
    ensure_member(db, viewer, workspace_id).await?;
    let rows: Vec<EntryRow> = sqlx::query_as(
        r#"SELECT t1.id, t1.type, t1.updated_at FROM (
             SELECT task_activities.id AS id, activity_types.type_code AS type,
                    task_activities.updated_at AS updated_at
             FROM task_activities
             LEFT JOIN activity_types ON task_activities.activity_type_id = activity_types.id
             WHERE task_activities.workspace_id = $1
               AND EXISTS (SELECT 1 FROM task_activity_tasks
                           WHERE task_activity_tasks.task_activity_id = task_activities.id
                             AND planio_task_visible(task_activity_tasks.task_id, $2))
             UNION
             SELECT workspace_activities.id, activity_types.type_code, workspace_activities.updated_at
             FROM workspace_activities
             LEFT JOIN activity_types ON workspace_activities.activity_type_id = activity_types.id
             WHERE workspace_activities.workspace_id = $1
               AND planio_project_visible(workspace_activities.project_id, $2)
               AND EXISTS (SELECT 1 FROM workspace_activity_tasks
                           WHERE workspace_activity_tasks.workspace_activity_id = workspace_activities.id)
           ) AS t1
           ORDER BY t1.updated_at, t1.id"#,
    )
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    Ok(entries(rows))
}

/// `archivedActivities(where: {workspaceId})`: the UNION of archived task and archived
/// workspace activities of the workspace (no "has tasks" condition), ordered
/// by `updated_at` (plus `id`). Members only.
pub async fn archived_activities(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
) -> Result<Vec<ActivityEntry>> {
    ensure_member(db, viewer, workspace_id).await?;
    let rows: Vec<EntryRow> = sqlx::query_as(
        r#"SELECT t1.id, t1.type, t1.updated_at FROM (
             SELECT archived_task_activities.id AS id, activity_types.type_code AS type,
                    archived_task_activities.updated_at AS updated_at
             FROM archived_task_activities
             LEFT JOIN activity_types ON archived_task_activities.activity_type_id = activity_types.id
             WHERE archived_task_activities.workspace_id = $1
             UNION
             SELECT archived_workspace_activities.id, activity_types.type_code,
                    archived_workspace_activities.updated_at
             FROM archived_workspace_activities
             LEFT JOIN activity_types ON archived_workspace_activities.activity_type_id = activity_types.id
             WHERE archived_workspace_activities.workspace_id = $1
               AND planio_project_visible(archived_workspace_activities.project_id, $2)
           ) AS t1
           ORDER BY t1.updated_at, t1.id"#,
    )
    .bind(workspace_id)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    Ok(entries(rows))
}

/// The workspace for a new activity row. `Create*ActivityInput` has no
/// `workspaceId`, so this uses the only workspace the
/// viewer and the teammate share; `Invalid` if there is none or several.
async fn inferred_workspace(db: &Db, viewer: &str, teammate_id: &str) -> Result<String> {
    let ws: Vec<String> = sqlx::query_scalar(
        r#"SELECT DISTINCT a.workspace_id FROM workspace_teammates a
           JOIN workspace_teammates b ON a.workspace_id = b.workspace_id
           WHERE a.teammate_id = $1 AND b.teammate_id = $2"#,
    )
    .bind(viewer)
    .bind(teammate_id)
    .fetch_all(db)
    .await?;
    match ws.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(Error::Invalid("the teammate shares no workspace with you".into())),
        _ => Err(Error::Invalid(
            "the teammate shares several workspaces with you; the activity's workspace is ambiguous".into(),
        )),
    }
}

/// An activity table (`*_activities`): has `workspace_id`.
async fn activity_workspace<T: Prefixed>(db: &Db, id: &str) -> Result<String> {
    let sql = format!(r#"SELECT workspace_id FROM "{}" WHERE id = $1"#, T::TABLE);
    sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("{} {id}", T::TABLE)))
}

async fn write<T: Row>(
    db: &Db,
    f: impl AsyncFnOnce(&mut sqlx::PgConnection) -> Result<T>,
) -> Result<T> {
    let mut tx = db.begin().await?;
    let row = f(&mut tx).await?;
    tx.commit().await?;
    Ok(row)
}

/// `createTaskActivity` (workspace inferred, see [`inferred_workspace`]).
pub async fn create_task_activity(
    db: &Db,
    viewer: &str,
    activity_type_id: String,
    teammate_id: String,
) -> Result<TaskActivity> {
    let ws = inferred_workspace(db, viewer, &teammate_id).await?;
    write(db, async |c| {
        create(
            c,
            vec![
                ("activity_type_id", activity_type_id.into()),
                ("teammate_id", teammate_id.into()),
                ("workspace_id", ws.into()),
            ],
        )
        .await
    })
    .await
}

/// `createArchivedTaskActivity` (workspace inferred like task activities).
pub async fn create_archived_task_activity(
    db: &Db,
    viewer: &str,
    activity_type_id: String,
    teammate_id: String,
) -> Result<ArchivedTaskActivity> {
    let ws = inferred_workspace(db, viewer, &teammate_id).await?;
    write(db, async |c| {
        create(
            c,
            vec![
                ("activity_type_id", activity_type_id.into()),
                ("teammate_id", teammate_id.into()),
                ("workspace_id", ws.into()),
            ],
        )
        .await
    })
    .await
}

/// `createWorkspaceActivity` / `createArchivedWorkspaceActivity`: a workspace
/// activity also needs a project, which the input cannot carry, so these
/// refuse with `Invalid` after the usual checks; these rows are created by the task operations.
pub async fn create_workspace_activity(
    db: &Db,
    viewer: &str,
    teammate_id: &str,
) -> Result<WorkspaceActivity> {
    inferred_workspace(db, viewer, teammate_id).await?;
    Err(Error::Invalid(
        "a workspace activity needs a project and workspace, which CreateWorkspaceActivityInput cannot carry".into(),
    ))
}

/// See [`create_workspace_activity`].
pub async fn create_archived_workspace_activity(
    db: &Db,
    viewer: &str,
    teammate_id: &str,
) -> Result<ArchivedWorkspaceActivity> {
    inferred_workspace(db, viewer, teammate_id).await?;
    Err(Error::Invalid(
        "an archived workspace activity needs a project and workspace, which \
         CreateArchivedWorkspaceActivityInput cannot carry"
            .into(),
    ))
}

/// `update{Task,WorkspaceActivity,ArchivedTask,ArchivedWorkspace}Activity`:
/// only `teammateId` can change. Members of the activity's workspace.
pub async fn update_activity<T: Row>(
    db: &Db,
    viewer: &str,
    id: &str,
    teammate_id: Option<String>,
) -> Result<T> {
    ensure_member(db, viewer, &activity_workspace::<T>(db, id).await?).await?;
    write(db, async |c| {
        update::<T>(c, id, vec![("teammate_id", opt(teammate_id))]).await
    })
    .await
}

/// A link table between an activity (`P`) and a task, e.g.
/// `task_activity_tasks.task_activity_id`.
pub trait ActivityTaskLink: Row {
    type Parent: Prefixed;
    const PARENT_COLUMN: &'static str;
    fn parent_id(&self) -> &str;
}

macro_rules! link {
    ($t:ty, $p:ty, $col:literal, $field:ident) => {
        impl ActivityTaskLink for $t {
            type Parent = $p;
            const PARENT_COLUMN: &'static str = $col;
            fn parent_id(&self) -> &str {
                &self.$field
            }
        }
    };
}
link!(
    TaskActivityTask,
    TaskActivity,
    "task_activity_id",
    task_activity_id
);
link!(
    WorkspaceActivityTask,
    WorkspaceActivity,
    "workspace_activity_id",
    workspace_activity_id
);
link!(
    ArchivedTaskActivityTask,
    ArchivedTaskActivity,
    "archived_task_activity_id",
    archived_task_activity_id
);
link!(
    ArchivedWorkspaceActivityTask,
    ArchivedWorkspaceActivity,
    "archived_workspace_activity_id",
    archived_workspace_activity_id
);

/// Whether a task (or, for a subtask, one of its ancestors) is in the
/// workspace through a project or a teammate's My Tasks row.
async fn task_in_workspace(db: &Db, task_id: &str, workspace_id: &str) -> Result<()> {
    let ok: bool = sqlx::query_scalar(
        r#"WITH RECURSIVE chain (id, parent) AS (
             SELECT id, task_parent_id FROM tasks WHERE id = $1
             UNION
             SELECT t.id, t.task_parent_id FROM tasks t JOIN chain c ON t.id = c.parent
           )
           SELECT EXISTS (SELECT 1 FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
                          WHERE pt.task_id IN (SELECT id FROM chain) AND p.workspace_id = $2)
              OR EXISTS (SELECT 1 FROM teammate_tasks tt
                         WHERE tt.task_id IN (SELECT id FROM chain) AND tt.workspace_id = $2)"#,
    )
    .bind(task_id)
    .bind(workspace_id)
    .fetch_one(db)
    .await?;
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(
            "the task does not belong to the activity's workspace".into(),
        ))
    }
}

/// `create*ActivityTask`: link a task to an activity (members of the
/// activity's workspace; the task must be in that workspace).
pub async fn create_activity_task<T: ActivityTaskLink>(
    db: &Db,
    viewer: &str,
    parent_id: String,
    task_id: String,
) -> Result<T> {
    let ws = activity_workspace::<T::Parent>(db, &parent_id).await?;
    ensure_member(db, viewer, &ws).await?;
    task_in_workspace(db, &task_id, &ws).await?;
    write(db, async |c| {
        create::<T>(
            c,
            vec![
                (T::PARENT_COLUMN, parent_id.into()),
                ("task_id", task_id.into()),
            ],
        )
        .await
    })
    .await
}

/// `update*ActivityTask`: only `taskId` can change.
pub async fn update_activity_task<T: ActivityTaskLink>(
    db: &Db,
    viewer: &str,
    id: &str,
    task_id: Option<String>,
) -> Result<T> {
    let mut conn = db.acquire().await?;
    let current = get::<T>(&mut conn, id).await?;
    drop(conn);
    let ws = activity_workspace::<T::Parent>(db, current.parent_id()).await?;
    ensure_member(db, viewer, &ws).await?;
    if let Some(t) = &task_id {
        task_in_workspace(db, t, &ws).await?;
    }
    let cols: Vec<(&'static str, Option<V>)> = vec![("task_id", opt(task_id))];
    write(db, async |c| update::<T>(c, id, cols).await).await
}

/// Tables an Inbox entry moves between when it is archived or unarchived.
struct ArchiveTables {
    from: &'static str,
    to: &'static str,
    from_links: &'static str,
    to_links: &'static str,
    from_fk: &'static str,
    to_fk: &'static str,
    /// Extra activity columns besides the common ones.
    extra: &'static str,
}

fn archive_tables(kind: &str, archive: bool) -> Result<ArchiveTables> {
    let (live, archived) = match kind {
        "TASK" => (
            ("task_activities", "task_activity_tasks", "task_activity_id"),
            (
                "archived_task_activities",
                "archived_task_activity_tasks",
                "archived_task_activity_id",
            ),
        ),
        "WORKSPACE" => (
            (
                "workspace_activities",
                "workspace_activity_tasks",
                "workspace_activity_id",
            ),
            (
                "archived_workspace_activities",
                "archived_workspace_activity_tasks",
                "archived_workspace_activity_id",
            ),
        ),
        other => return Err(Error::Invalid(format!("unknown activity type {other:?}"))),
    };
    let extra = if kind == "WORKSPACE" {
        ", project_id"
    } else {
        ""
    };
    let ((from, from_links, from_fk), (to, to_links, to_fk)) = if archive {
        (live, archived)
    } else {
        (archived, live)
    };
    Ok(ArchiveTables {
        from,
        to,
        from_links,
        to_links,
        from_fk,
        to_fk,
        extra,
    })
}

/// Archive (or unarchive) an Inbox entry: move the activity row and its task
/// links between the live and archived tables in one transaction, keeping
/// their ids so clients can refer to the same entry before and after.
///
/// Archiving is persisted, so it survives a reload.
pub async fn set_archived(
    db: &Db,
    viewer: &str,
    id: &str,
    kind: &str,
    workspace_id: &str,
    archive: bool,
) -> Result<ActivityEntry> {
    crate::repo::util::ensure_member(db, viewer, workspace_id).await?;
    let t = archive_tables(kind, archive)?;
    let mut tx = db.begin().await?;
    let cols = format!(
        "id, created_at, activity_type_id, teammate_id, workspace_id{}",
        t.extra
    );
    let moved = sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO "{to}" ({cols}, updated_at)
           SELECT {cols}, now() FROM "{from}" WHERE id = $1 AND workspace_id = $2"#,
        to = t.to,
        from = t.from,
    )))
    .bind(id)
    .bind(workspace_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if moved == 0 {
        return Err(Error::NotFound(format!("activity {id}")));
    }
    sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO "{to_links}" (id, created_at, updated_at, {to_fk}, task_id)
           SELECT id, created_at, updated_at, {from_fk}, task_id FROM "{from_links}" WHERE {from_fk} = $1"#,
        to_links = t.to_links,
        to_fk = t.to_fk,
        from_fk = t.from_fk,
        from_links = t.from_links,
    )))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"DELETE FROM "{}" WHERE {} = $1"#,
        t.from_links, t.from_fk
    )))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"DELETE FROM "{}" WHERE id = $1"#,
        t.from
    )))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    let updated_at: DateTime<Utc> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        r#"SELECT updated_at FROM "{}" WHERE id = $1"#,
        t.to
    )))
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(ActivityEntry {
        id: id.to_owned(),
        kind: kind.to_owned(),
        updated_at,
    })
}
