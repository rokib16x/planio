//! Persistent manual order of tasks, sections and subtasks (see
//! `migrations/0003_ordering.sql`).
//!
//! Every ordered row has a `position double precision`; a list is read in
//! `(position, created_at, id)` order. A move writes one row: the moved row
//! gets the midpoint of its new neighbours' positions (or one past the
//! first/last). When two neighbours are closer than [`MIN_GAP`] (after many
//! moves into the same gap, or ties from concurrent appends), that one list is
//! renumbered 1, 2, 3, … in the same transaction and the renumbered rows are
//! returned so callers can broadcast them. New rows are appended by the
//! `planio_append_position` trigger.
//!
//! Each `move_*` function checks that the viewer belongs to the workspace and
//! that the row, the target list and the neighbours belong together, then runs
//! in one transaction. The rows of the target list are locked while the
//! position is computed, so concurrent moves into one list serialize.

use sqlx::{PgConnection, postgres::PgRow};

use super::util::ensure_member;
use crate::{
    Error, Result,
    db::Db,
    id::Prefixed,
    models::{ProjectTask, ProjectTaskSection, Task, TeammateTask, TeammateTaskSection},
};

/// Smallest gap between neighbours that still takes a midpoint.
pub const MIN_GAP: f64 = 1e-6;

/// An ordered list kind: the table and the columns that scope one list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    /// My Tasks rows of one section.
    TeammateTasks,
    /// Project rows of one section.
    ProjectTasks,
    /// A teammate's My Tasks sections in one workspace.
    TeammateTaskSections,
    /// A project's sections.
    ProjectTaskSections,
    /// The subtasks of one task.
    Subtasks,
}

impl List {
    pub fn table(self) -> &'static str {
        match self {
            Self::TeammateTasks => "teammate_tasks",
            Self::ProjectTasks => "project_tasks",
            Self::TeammateTaskSections => "teammate_task_sections",
            Self::ProjectTaskSections => "project_task_sections",
            Self::Subtasks => "tasks",
        }
    }

    fn scope_columns(self) -> &'static [&'static str] {
        match self {
            Self::TeammateTasks => &["teammate_task_section_id"],
            Self::ProjectTasks => &["project_task_section_id"],
            Self::TeammateTaskSections => &["teammate_id", "workspace_id"],
            Self::ProjectTaskSections => &["project_id"],
            Self::Subtasks => &["task_parent_id"],
        }
    }

    /// `"col1" = $1 AND "col2" = $2 …` (static column names only).
    fn scope_sql(self) -> String {
        self.scope_columns()
            .iter()
            .enumerate()
            .map(|(i, c)| format!(r#""{c}" = ${}"#, i + 1))
            .collect::<Vec<_>>()
            .join(" AND ")
    }
}

/// Where the moved row goes and which other rows were renumbered.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub position: f64,
    /// `(id, position)` of the other rows whose position changed.
    pub renumbered: Vec<(String, f64)>,
}

/// A moved row and the rows of its list that were renumbered with it.
#[derive(Debug, Clone)]
pub struct Moved<T> {
    pub row: T,
    pub renumbered: Vec<T>,
}

impl<T> Moved<T> {
    /// The moved row first, then the renumbered ones.
    pub fn into_rows(self) -> Vec<T> {
        let mut v = Vec::with_capacity(1 + self.renumbered.len());
        v.push(self.row);
        v.extend(self.renumbered);
        v
    }
}

/// Pure placement rule: `list` is the target list in order *without* the
/// moved row; `index` is where it goes. Returns the new position, or `None`
/// when the list must be renumbered first.
pub fn midpoint(list: &[f64], index: usize) -> Option<f64> {
    let prev = index.checked_sub(1).and_then(|i| list.get(i)).copied();
    let next = list.get(index).copied();
    match (prev, next) {
        (None, None) => Some(1.0),
        (Some(p), None) => Some(p + 1.0),
        (None, Some(n)) => Some(n - 1.0),
        (Some(p), Some(n)) => {
            let m = p + (n - p) / 2.0;
            (n - p >= MIN_GAP && p < m && m < n).then_some(m)
        }
    }
}

/// Compute the position of `id` in the list `list`/`scope` (scope values in
/// [`List::scope_columns`] order), right after `after_id` or right before
/// `before_id` (both are rows of that list; `after_id` wins when both are
/// given, the end of the list when neither is). Locks the list's rows and
/// renumbers them when needed (writing every changed row except `id`).
pub async fn place(
    conn: &mut PgConnection,
    list: List,
    scope: &[&str],
    id: &str,
    after_id: Option<&str>,
    before_id: Option<&str>,
) -> Result<Placement> {
    let sql = format!(
        r#"SELECT id, position FROM "{}" WHERE {} ORDER BY position, created_at, id FOR UPDATE"#,
        list.table(),
        list.scope_sql()
    );
    let mut q = sqlx::query_as::<_, (String, f64)>(sqlx::AssertSqlSafe(sql));
    for v in scope {
        q = q.bind(*v);
    }
    let mut rows: Vec<(String, f64)> = q.fetch_all(&mut *conn).await?;
    rows.retain(|(r, _)| r != id);
    let find = |anchor: &str| {
        rows.iter()
            .position(|(r, _)| r == anchor)
            .ok_or_else(|| Error::Invalid(format!("{anchor} is not in the target list")))
    };
    let index = match (after_id, before_id) {
        (Some(a), _) if a == id => {
            return Err(Error::Invalid("a row cannot be placed after itself".into()));
        }
        (_, Some(b)) if b == id => {
            return Err(Error::Invalid(
                "a row cannot be placed before itself".into(),
            ));
        }
        (Some(a), _) => find(a)? + 1,
        (None, Some(b)) => find(b)?,
        (None, None) => rows.len(),
    };
    let positions: Vec<f64> = rows.iter().map(|(_, p)| *p).collect();
    if let Some(position) = midpoint(&positions, index) {
        return Ok(Placement {
            position,
            renumbered: Vec::new(),
        });
    }
    // Renumber the list with the moved row at `index`: 1, 2, 3, …
    let mut renumbered = Vec::new();
    let mut position = 0.0;
    let mut n = 0.0;
    for i in 0..=rows.len() {
        if i == index {
            n += 1.0;
            position = n;
        }
        if let Some((rid, old)) = rows.get(i) {
            n += 1.0;
            if *old != n {
                renumbered.push((rid.clone(), n));
            }
        }
    }
    if !renumbered.is_empty() {
        let (ids, ps): (Vec<String>, Vec<f64>) = renumbered.iter().cloned().unzip();
        let sql = format!(
            r#"UPDATE "{}" AS t SET position = v.p FROM unnest($1::text[], $2::float8[]) AS v(id, p) WHERE t.id = v.id"#,
            list.table()
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(ids)
            .bind(ps)
            .execute(&mut *conn)
            .await?;
    }
    Ok(Placement {
        position,
        renumbered,
    })
}

/// Rows of `T` by id, in list order.
async fn rows_by_ids<T>(conn: &mut PgConnection, ids: Vec<String>) -> Result<Vec<T>>
where
    T: Prefixed + for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin,
{
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        r#"SELECT * FROM "{}" WHERE id = ANY($1) ORDER BY position, created_at, id"#,
        T::TABLE
    );
    Ok(sqlx::query_as::<_, T>(sqlx::AssertSqlSafe(sql))
        .bind(ids)
        .fetch_all(conn)
        .await?)
}

async fn row_for_update<T>(conn: &mut PgConnection, id: &str) -> Result<T>
where
    T: Prefixed + for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin,
{
    let sql = format!(r#"SELECT * FROM "{}" WHERE id = $1 FOR UPDATE"#, T::TABLE);
    sqlx::query_as::<_, T>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("{} {id}", T::TABLE)))
}

fn renumbered_ids(p: &Placement) -> Vec<String> {
    p.renumbered.iter().map(|(id, _)| id.clone()).collect()
}

async fn project_workspace(conn: &mut PgConnection, project_id: &str) -> Result<String> {
    sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("projects {project_id}")))
}

/// `moveTeammateTask`: put a My Tasks row into `section_id` (possibly another
/// section of the same teammate and workspace) after/before a neighbour.
pub async fn move_teammate_task(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    id: &str,
    section_id: &str,
    after_id: Option<&str>,
    before_id: Option<&str>,
) -> Result<Moved<TeammateTask>> {
    ensure_member(db, viewer, workspace_id).await?;
    let mut tx = db.begin().await?;
    let row: TeammateTask = row_for_update(&mut tx, id).await?;
    if row.workspace_id != workspace_id {
        return Err(Error::Forbidden);
    }
    let section: TeammateTaskSection = super::util::find(db, section_id).await?;
    if section.teammate_id != row.teammate_id || section.workspace_id != row.workspace_id {
        return Err(Error::Invalid(
            "the section belongs to another teammate or workspace".into(),
        ));
    }
    let p = place(
        &mut tx,
        List::TeammateTasks,
        &[section_id],
        id,
        after_id,
        before_id,
    )
    .await?;
    let row: TeammateTask = sqlx::query_as(
        "UPDATE teammate_tasks SET teammate_task_section_id = $2, position = $3, updated_at = now() \
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(section_id)
    .bind(p.position)
    .fetch_one(&mut *tx)
    .await?;
    let renumbered = rows_by_ids(&mut tx, renumbered_ids(&p)).await?;
    tx.commit().await?;
    Ok(Moved { row, renumbered })
}

/// `moveProjectTask`: put a project row into `section_id` (a section of the
/// same project) after/before a neighbour.
pub async fn move_project_task(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    id: &str,
    section_id: &str,
    after_id: Option<&str>,
    before_id: Option<&str>,
) -> Result<Moved<ProjectTask>> {
    ensure_member(db, viewer, workspace_id).await?;
    let mut tx = db.begin().await?;
    let row: ProjectTask = row_for_update(&mut tx, id).await?;
    if project_workspace(&mut tx, &row.project_id).await? != workspace_id {
        return Err(Error::Forbidden);
    }
    let section: ProjectTaskSection = super::util::find(db, section_id).await?;
    if section.project_id != row.project_id {
        return Err(Error::Invalid(
            "the section belongs to another project".into(),
        ));
    }
    let p = place(
        &mut tx,
        List::ProjectTasks,
        &[section_id],
        id,
        after_id,
        before_id,
    )
    .await?;
    let row: ProjectTask = sqlx::query_as(
        "UPDATE project_tasks SET project_task_section_id = $2, position = $3, updated_at = now() \
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(section_id)
    .bind(p.position)
    .fetch_one(&mut *tx)
    .await?;
    let renumbered = rows_by_ids(&mut tx, renumbered_ids(&p)).await?;
    tx.commit().await?;
    Ok(Moved { row, renumbered })
}

/// `moveTeammateTaskSection`: reorder a My Tasks section among the teammate's
/// sections of its workspace.
pub async fn move_teammate_task_section(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    id: &str,
    after_id: Option<&str>,
    before_id: Option<&str>,
) -> Result<Moved<TeammateTaskSection>> {
    ensure_member(db, viewer, workspace_id).await?;
    let mut tx = db.begin().await?;
    let row: TeammateTaskSection = row_for_update(&mut tx, id).await?;
    if row.workspace_id != workspace_id {
        return Err(Error::Forbidden);
    }
    let scope = [row.teammate_id.as_str(), row.workspace_id.as_str()];
    let p = place(
        &mut tx,
        List::TeammateTaskSections,
        &scope,
        id,
        after_id,
        before_id,
    )
    .await?;
    let row: TeammateTaskSection = sqlx::query_as(
        "UPDATE teammate_task_sections SET position = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(p.position)
    .fetch_one(&mut *tx)
    .await?;
    let renumbered = rows_by_ids(&mut tx, renumbered_ids(&p)).await?;
    tx.commit().await?;
    Ok(Moved { row, renumbered })
}

/// `moveProjectTaskSection`: reorder a section among its project's sections.
pub async fn move_project_task_section(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    id: &str,
    after_id: Option<&str>,
    before_id: Option<&str>,
) -> Result<Moved<ProjectTaskSection>> {
    ensure_member(db, viewer, workspace_id).await?;
    let mut tx = db.begin().await?;
    let row: ProjectTaskSection = row_for_update(&mut tx, id).await?;
    if project_workspace(&mut tx, &row.project_id).await? != workspace_id {
        return Err(Error::Forbidden);
    }
    let p = place(
        &mut tx,
        List::ProjectTaskSections,
        &[&row.project_id],
        id,
        after_id,
        before_id,
    )
    .await?;
    let row: ProjectTaskSection = sqlx::query_as(
        "UPDATE project_task_sections SET position = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(p.position)
    .fetch_one(&mut *tx)
    .await?;
    let renumbered = rows_by_ids(&mut tx, renumbered_ids(&p)).await?;
    tx.commit().await?;
    Ok(Moved { row, renumbered })
}

/// `moveSubtask`: reorder a subtask among its parent's subtasks.
pub async fn move_subtask(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    id: &str,
    after_id: Option<&str>,
    before_id: Option<&str>,
) -> Result<Moved<Task>> {
    let task: Task = super::util::find(db, id).await?;
    let parent = task
        .task_parent_id
        .clone()
        .ok_or_else(|| Error::Invalid(format!("task {id} is not a subtask")))?;
    // The parent decides where the subtask list lives.
    super::tasks::ensure_task_access(db, viewer, &parent, workspace_id).await?;
    let mut tx = db.begin().await?;
    let row: Task = row_for_update(&mut tx, id).await?;
    if row.task_parent_id.as_deref() != Some(parent.as_str()) {
        return Err(Error::Conflict(format!("task {id} changed parent")));
    }
    let p = place(&mut tx, List::Subtasks, &[&parent], id, after_id, before_id).await?;
    let row: Task = sqlx::query_as(
        "UPDATE tasks SET position = $2, updated_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(p.position)
    .fetch_one(&mut *tx)
    .await?;
    let renumbered = rows_by_ids(&mut tx, renumbered_ids(&p)).await?;
    tx.commit().await?;
    Ok(Moved { row, renumbered })
}

/// Position for a row restored with its original creation time (undo of a
/// section delete): right after the sibling created last before it, so it
/// comes back where creation order used to show it. `None` (append) for an
/// empty list.
pub async fn restored_position(
    conn: &mut PgConnection,
    list: List,
    scope: &[&str],
    created_at: chrono::DateTime<chrono::Utc>,
) -> Result<Option<f64>> {
    let sql = format!(
        r#"SELECT position, created_at < ${} FROM "{}" WHERE {} ORDER BY position, created_at, id"#,
        scope.len() + 1,
        list.table(),
        list.scope_sql()
    );
    let mut q = sqlx::query_as::<_, (f64, bool)>(sqlx::AssertSqlSafe(sql));
    for v in scope {
        q = q.bind(*v);
    }
    let rows: Vec<(f64, bool)> = q.bind(created_at).fetch_all(conn).await?;
    if rows.is_empty() {
        return Ok(None);
    }
    // Sibling created last before it (in list order, the last such one).
    let index = rows
        .iter()
        .rposition(|(_, older)| *older)
        .map_or(0, |i| i + 1);
    let positions: Vec<f64> = rows.iter().map(|(p, _)| *p).collect();
    // A too-small gap just yields a tie, broken by creation time.
    Ok(Some(
        midpoint(&positions, index).unwrap_or(positions[index.min(positions.len() - 1)]),
    ))
}

#[cfg(test)]
mod tests {
    use super::midpoint;

    #[test]
    fn midpoints() {
        assert_eq!(midpoint(&[], 0), Some(1.0));
        assert_eq!(midpoint(&[1.0, 2.0], 0), Some(0.0));
        assert_eq!(midpoint(&[1.0, 2.0], 1), Some(1.5));
        assert_eq!(midpoint(&[1.0, 2.0], 2), Some(3.0));
        assert_eq!(midpoint(&[1.0, 1.0], 1), None);
        assert_eq!(midpoint(&[1.0, 1.0 + 1e-9], 1), None);
    }
}
