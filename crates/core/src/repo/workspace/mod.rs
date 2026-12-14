//! Workspace, project, lookup and Inbox (activity) business logic, shared by
//! the GraphQL resolvers.
//!
//! Every write runs in one transaction. Authorization:
//! - workspace-scoped reads and writes require the viewer to be a member of
//!   the workspace ([`ensure_member`]);
//! - favorites and `updateTeammate` only act on the viewer's own rows;
//! - lookup tables (colors, icons, project colors/icons, file types, task
//!   priorities, task columns, list statuses, activity types) are admin data:
//!   only a teammate who owns at least one workspace
//!   (`workspace_teammates.is_owner`) may create or update them
//!   ([`ensure_lookup_admin`]).

use sqlx::{PgConnection, postgres::PgRow};

use crate::{Error, Result, db::Db, id::Prefixed, seed::util::V};

pub mod activities;
pub mod favorites;
pub mod features;
pub mod lookups;
pub mod projects;
pub mod workspaces;

pub use super::util::ensure_member;

/// Row types the generic helpers below can read back.
pub trait Row: Prefixed + for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin {}
impl<T: Prefixed + for<'r> sqlx::FromRow<'r, PgRow> + Send + Unpin> Row for T {}

/// Fail with `Forbidden` unless `teammate_id` is the viewer.
pub fn ensure_self(viewer: &str, teammate_id: &str) -> Result<()> {
    if viewer == teammate_id {
        Ok(())
    } else {
        Err(Error::Forbidden)
    }
}

/// Fail with `Forbidden` unless the viewer is an instance admin. Lookup
/// tables (colors, icons, priorities, activity types…) are shared by every
/// workspace on the server, so a workspace owner (which every sign-up is) may
/// not change them (security review). Instance admins are the emails in
/// `PLANIO_INSTANCE_ADMINS` (comma-separated) or, when it is unset, the
/// owners of the server's first workspace(s) (seeded ones share a timestamp).
pub async fn ensure_lookup_admin(db: &Db, viewer: &str) -> Result<()> {
    let admins: Vec<String> = std::env::var("PLANIO_INSTANCE_ADMINS")
        .unwrap_or_default()
        .split(',')
        .map(|e| e.trim().to_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    let ok: bool = if admins.is_empty() {
        sqlx::query_scalar(
            r#"SELECT EXISTS (SELECT 1 FROM workspace_teammates wt
                 WHERE wt.teammate_id = $1 AND wt.is_owner
                   AND wt.workspace_id IN (SELECT id FROM workspaces WHERE created_at = (SELECT min(created_at) FROM workspaces)))"#,
        )
        .bind(viewer)
        .fetch_one(db)
        .await?
    } else {
        sqlx::query_scalar("SELECT lower(email) = ANY($2) FROM teammates WHERE id = $1")
            .bind(viewer)
            .bind(&admins)
            .fetch_optional(db)
            .await?
            .unwrap_or(false)
    };
    if ok { Ok(()) } else { Err(Error::Forbidden) }
}

/// A row by id inside a transaction.
pub(crate) async fn get<T: Row>(conn: &mut PgConnection, id: &str) -> Result<T> {
    let sql = format!(r#"SELECT * FROM "{}" WHERE id = $1"#, T::TABLE);
    sqlx::query_as::<_, T>(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("{} {id}", T::TABLE)))
}

/// Insert a row (fresh prefixed id, `clock_timestamp()` timestamps) and read it back.
pub(crate) async fn create<T: Row>(
    conn: &mut PgConnection,
    cols: Vec<(&'static str, V)>,
) -> Result<T> {
    let id = crate::seed::util::insert::<T>(conn, cols).await?;
    get::<T>(conn, &id).await
}

/// `UPDATE … SET` the columns that are `Some`,
/// bump `updated_at`, and return the row. `NotFound` if there is no such row.
pub(crate) async fn update<T: Row>(
    conn: &mut PgConnection,
    id: &str,
    cols: Vec<(&'static str, Option<V>)>,
) -> Result<T> {
    let cols: Vec<(&'static str, V)> = cols
        .into_iter()
        .filter_map(|(n, v)| v.map(|v| (n, v)))
        .collect();
    let mut sets = vec![r#""updated_at" = now()"#.to_owned()];
    for (i, (name, _)) in cols.iter().enumerate() {
        sets.push(format!(r#""{name}" = ${}"#, i + 2));
    }
    let sql = format!(
        r#"UPDATE "{}" SET {} WHERE id = $1 RETURNING *"#,
        T::TABLE,
        sets.join(", ")
    );
    let mut q = sqlx::query_as::<_, T>(sqlx::AssertSqlSafe(sql)).bind(id.to_owned());
    for (_, v) in cols {
        q = match v {
            V::Str(v) => q.bind(v),
            V::OptStr(v) => q.bind(v),
            V::Bool(v) => q.bind(v),
            V::Int(v) => q.bind(v),
            V::Json(v) => q.bind(v),
            V::Time(v) => q.bind(v),
            V::OptTime(v) => q.bind(v),
        };
    }
    q.fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("{} {id}", T::TABLE)))
}

/// `Some(V)` from an optional value, for [`update`].
pub(crate) fn opt<T: Into<V>>(v: Option<T>) -> Option<V> {
    v.map(Into::into)
}

/// The workspace a project belongs to.
pub(crate) async fn project_workspace(db: &Db, project_id: &str) -> Result<String> {
    sqlx::query_scalar("SELECT workspace_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error::NotFound(format!("projects {project_id}")))
}
