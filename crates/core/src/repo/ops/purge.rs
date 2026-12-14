//! Permanent deletion of soft-deleted workspaces after their restore window
//! (`workspace_deletions.restore_until`, 30 days, see `collab::admin`).
//!
//! A workspace owns rows in most tables, mostly through foreign keys without
//! `ON DELETE CASCADE`, and new tables keep being added. So instead of a hand
//! kept list, the purge walks the foreign-key graph from the catalog:
//!
//! 1. Seed the doomed set with the workspace and its tasks (tasks placed in
//!    its My Tasks or projects, or in its trash, plus their subtasks; a task
//!    also placed in another workspace is kept).
//! 2. Every row referencing a doomed row through a `NO ACTION`, `RESTRICT` or
//!    `CASCADE` foreign key is doomed too, until nothing new is found
//!    (`SET NULL` / `SET DEFAULT` references are left to Postgres). Doomed
//!    primary keys are collected in temporary tables.
//! 3. Rows are deleted children first (retrying with savepoints where tables
//!    reference each other), in one transaction.
//! 4. After commit the stored bytes of the workspace's media (and of task
//!    files no other row uses) are removed through the media storage layer.
//!
//! As a guard, the purge aborts if the walk reaches `teammates` or another
//! workspace.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use chrono::{DateTime, Utc};
use sqlx::PgConnection;

use crate::{Error, Result, db::Db, repo::media::Media};

/// Tables the walk must never reach (it would mean deleting people).
const PROTECTED: &[&str] = &["teammates", "sessions"];

#[derive(Debug, Clone)]
struct ForeignKey {
    child: String,
    child_cols: Vec<String>,
    parent: String,
    parent_cols: Vec<String>,
    /// `pg_constraint.confdeltype`: a (no action), r (restrict), c (cascade),
    /// n (set null), d (set default).
    action: String,
}

/// `(child, child columns, parent, parent columns, on delete)` from `pg_constraint`.
type FkRow = (String, Vec<String>, String, Vec<String>, String);

struct Catalog {
    fks: Vec<ForeignKey>,
    pks: BTreeMap<String, Vec<String>>,
}

fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn cols(prefix: &str, cols: &[String]) -> String {
    cols.iter()
        .map(|c| format!("{prefix}{}", ident(c)))
        .collect::<Vec<_>>()
        .join(", ")
}

async fn load_catalog(conn: &mut PgConnection) -> Result<Catalog> {
    let fks: Vec<FkRow> = sqlx::query_as(
        r#"SELECT r.relname::text,
                  array(SELECT a.attname::text FROM unnest(c.conkey) WITH ORDINALITY k(n, o)
                        JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.n ORDER BY k.o),
                  pr.relname::text,
                  array(SELECT a.attname::text FROM unnest(c.confkey) WITH ORDINALITY k(n, o)
                        JOIN pg_attribute a ON a.attrelid = c.confrelid AND a.attnum = k.n ORDER BY k.o),
                  c.confdeltype::text
           FROM pg_constraint c
           JOIN pg_class r ON r.oid = c.conrelid
           JOIN pg_class pr ON pr.oid = c.confrelid
           WHERE c.contype = 'f' AND r.relnamespace = 'public'::regnamespace
           ORDER BY 1, 3, c.conname"#,
    )
    .fetch_all(&mut *conn)
    .await?;
    let pks: Vec<(String, Vec<String>)> = sqlx::query_as(
        r#"SELECT r.relname::text,
                  array(SELECT a.attname::text FROM unnest(c.conkey) WITH ORDINALITY k(n, o)
                        JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.n ORDER BY k.o)
           FROM pg_constraint c JOIN pg_class r ON r.oid = c.conrelid
           WHERE c.contype = 'p' AND r.relnamespace = 'public'::regnamespace"#,
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(Catalog {
        fks: fks
            .into_iter()
            .map(
                |(child, child_cols, parent, parent_cols, action)| ForeignKey {
                    child,
                    child_cols,
                    parent,
                    parent_cols,
                    action,
                },
            )
            .collect(),
        pks: pks.into_iter().collect(),
    })
}

/// The doomed primary keys of each table, in temporary tables.
struct Doomed<'c> {
    catalog: &'c Catalog,
    /// table -> temp table name
    temp: BTreeMap<String, String>,
}

impl<'c> Doomed<'c> {
    fn pk(&self, table: &str) -> Result<&'c Vec<String>> {
        self.catalog.pks.get(table).ok_or_else(|| {
            Error::Internal(format!(
                "purge reached table {table}, which has no primary key"
            ))
        })
    }

    async fn ensure(&mut self, conn: &mut PgConnection, table: &str) -> Result<String> {
        if PROTECTED.contains(&table) {
            return Err(Error::Internal(format!(
                "purge would delete rows of {table}; aborted"
            )));
        }
        if let Some(t) = self.temp.get(table) {
            return Ok(t.clone());
        }
        let pk = self.pk(table)?;
        let name = format!("_purge_{}", self.temp.len());
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE TEMP TABLE {name} ON COMMIT DROP AS SELECT {} FROM {} WHERE false",
            cols("", pk),
            ident(table)
        )))
        .execute(&mut *conn)
        .await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE UNIQUE INDEX ON {name} ({})",
            cols("", pk)
        )))
        .execute(&mut *conn)
        .await?;
        self.temp.insert(table.to_owned(), name.clone());
        Ok(name)
    }
}

/// What a purge removed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PurgeReport {
    /// Rows deleted per table.
    pub rows: BTreeMap<String, u64>,
    /// Stored objects (originals and thumbnails) removed from storage.
    pub stored_objects_removed: usize,
}

impl PurgeReport {
    pub fn total_rows(&self) -> u64 {
        self.rows.values().sum()
    }
}

/// Purge every workspace whose restore window ended before `now`. Returns how
/// many were purged; a workspace that cannot be purged is logged and skipped.
pub async fn purge_deleted_workspaces(
    db: &Db,
    media: Option<&Media>,
    now: DateTime<Utc>,
) -> Result<usize> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT workspace_id FROM workspace_deletions WHERE restore_until < $1 ORDER BY restore_until",
    )
    .bind(now)
    .fetch_all(db)
    .await?;
    let mut n = 0;
    for id in ids {
        match purge_workspace(db, media, &id, now).await {
            Ok(report) => {
                tracing::info!(workspace = %id, rows = report.total_rows(),
                    stored_objects = report.stored_objects_removed, "purged a deleted workspace");
                n += 1;
            }
            Err(e) => {
                tracing::warn!(workspace = %id, error = %e, "could not purge a deleted workspace")
            }
        }
    }
    Ok(n)
}

/// Permanently delete one soft-deleted workspace whose restore window ended
/// before `now`, with everything that belongs to it.
pub async fn purge_workspace(
    db: &Db,
    media: Option<&Media>,
    workspace_id: &str,
    now: DateTime<Utc>,
) -> Result<PurgeReport> {
    let mut tx = db.begin().await?;
    // Same lock order as restore / delete (`collab::admin`): the workspace row first.
    sqlx::query("SELECT 1 FROM workspaces WHERE id = $1 FOR UPDATE")
        .bind(workspace_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| Error::NotFound(format!("workspaces {workspace_id}")))?;
    let due: Option<bool> = sqlx::query_scalar(
        "SELECT restore_until < $2 FROM workspace_deletions WHERE workspace_id = $1 FOR UPDATE",
    )
    .bind(workspace_id)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?;
    match due {
        None => return Err(Error::Invalid("the workspace is not deleted".into())),
        Some(false) => {
            return Err(Error::Invalid("the workspace can still be restored".into()));
        }
        Some(true) => {}
    }

    let catalog = load_catalog(&mut tx).await?;
    let mut doomed = Doomed {
        catalog: &catalog,
        temp: BTreeMap::new(),
    };

    // 1. Seeds: the workspace and its tasks.
    let ws_temp = doomed.ensure(&mut tx, "workspaces").await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {ws_temp} (id) VALUES ($1)"
    )))
    .bind(workspace_id)
    .execute(&mut *tx)
    .await?;
    let task_temp = doomed.ensure(&mut tx, "tasks").await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"WITH RECURSIVE placed AS (
             SELECT task_id FROM teammate_tasks WHERE workspace_id = $1
             UNION SELECT pt.task_id FROM project_tasks pt
                   JOIN projects p ON p.id = pt.project_id WHERE p.workspace_id = $1
             UNION SELECT task_id FROM deleted_tasks WHERE workspace_id = $1
             UNION SELECT task_id FROM deleted_teammate_tasks WHERE workspace_id = $1
             UNION SELECT dpt.task_id FROM deleted_project_tasks dpt
                   JOIN projects p ON p.id = dpt.project_id WHERE p.workspace_id = $1
           ), tree AS (
             SELECT t.id FROM tasks t WHERE t.id IN (SELECT task_id FROM placed)
             UNION SELECT s.id FROM tasks s JOIN tree ON s.task_parent_id = tree.id
           )
           INSERT INTO {task_temp} (id)
           SELECT tree.id FROM tree
           WHERE NOT EXISTS (SELECT 1 FROM teammate_tasks x
                             WHERE x.task_id = tree.id AND x.workspace_id <> $1)
             AND NOT EXISTS (SELECT 1 FROM project_tasks x JOIN projects p ON p.id = x.project_id
                             WHERE x.task_id = tree.id AND p.workspace_id <> $1)
           ON CONFLICT DO NOTHING"#
    )))
    .bind(workspace_id)
    .execute(&mut *tx)
    .await?;

    // 2. Everything that references doomed rows.
    let follow: Vec<&ForeignKey> = catalog
        .fks
        .iter()
        .filter(|f| matches!(f.action.as_str(), "a" | "r" | "c"))
        .collect();
    loop {
        let mut added = 0;
        for fk in &follow {
            let Some(parent_temp) = doomed.temp.get(&fk.parent).cloned() else {
                continue;
            };
            let child_temp = doomed.ensure(&mut tx, &fk.child).await?;
            let parent_pk = doomed.pk(&fk.parent)?;
            let child_pk = doomed.pk(&fk.child)?;
            let join_fk = fk
                .child_cols
                .iter()
                .zip(&fk.parent_cols)
                .map(|(c, p)| format!("c.{} = p.{}", ident(c), ident(p)))
                .collect::<Vec<_>>()
                .join(" AND ");
            let join_doomed = parent_pk
                .iter()
                .map(|k| format!("p.{0} = d.{0}", ident(k)))
                .collect::<Vec<_>>()
                .join(" AND ");
            added += sqlx::query(sqlx::AssertSqlSafe(format!(
                r#"INSERT INTO {child_temp} ({child_cols})
                   SELECT {c_cols} FROM {child} c
                   JOIN {parent} p ON {join_fk}
                   JOIN {parent_temp} d ON {join_doomed}
                   ON CONFLICT DO NOTHING"#,
                child_cols = cols("", child_pk),
                c_cols = cols("c.", child_pk),
                child = ident(&fk.child),
                parent = ident(&fk.parent),
            )))
            .execute(&mut *tx)
            .await?
            .rows_affected();
        }
        if added == 0 {
            break;
        }
    }
    let workspaces: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM {ws_temp}"
    )))
    .fetch_one(&mut *tx)
    .await?;
    if workspaces != 1 {
        return Err(Error::Internal(
            "purge reached another workspace; aborted".into(),
        ));
    }

    // Stored bytes to remove after commit: the workspace's media objects…
    let objects: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT key, jsonb_path_query_array(thumbnails, '$[*].key') FROM media_objects WHERE workspace_id = $1",
    )
    .bind(workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    // …and task files (current and in the Undo window) of the doomed tasks.
    let mut file_srcs: Vec<String> = Vec::new();
    if let Some(files_temp) = doomed.temp.get("task_files") {
        file_srcs.extend(
            sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(format!(
                "SELECT src FROM task_files WHERE id IN (SELECT id FROM {files_temp})"
            )))
            .fetch_all(&mut *tx)
            .await?,
        );
    }
    file_srcs.extend(
        sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(format!(
            "DELETE FROM deleted_task_files WHERE task_id IN (SELECT id FROM {task_temp}) RETURNING src"
        )))
        .fetch_all(&mut *tx)
        .await?,
    );

    // 3. Delete, children first.
    let tables: BTreeSet<String> = doomed.temp.keys().cloned().collect();
    let mut pending = delete_order(&tables, &follow);
    let mut report = PurgeReport::default();
    while !pending.is_empty() {
        let mut retry = Vec::new();
        for table in &pending {
            let temp = &doomed.temp[table];
            let pk = doomed.pk(table)?;
            sqlx::query("SAVEPOINT planio_purge")
                .execute(&mut *tx)
                .await?;
            let deleted = sqlx::query(sqlx::AssertSqlSafe(format!(
                "DELETE FROM {} WHERE ({}) IN (SELECT {} FROM {temp})",
                ident(table),
                cols("", pk),
                cols("", pk)
            )))
            .execute(&mut *tx)
            .await;
            match deleted {
                Ok(r) => {
                    sqlx::query("RELEASE SAVEPOINT planio_purge")
                        .execute(&mut *tx)
                        .await?;
                    if r.rows_affected() > 0 {
                        *report.rows.entry(table.clone()).or_default() += r.rows_affected();
                    }
                }
                Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("23503") => {
                    sqlx::query("ROLLBACK TO SAVEPOINT planio_purge")
                        .execute(&mut *tx)
                        .await?;
                    retry.push(table.clone());
                }
                Err(e) => return Err(e.into()),
            }
        }
        if retry.len() == pending.len() {
            return Err(Error::Internal(format!(
                "purge could not delete rows of {}",
                retry.join(", ")
            )));
        }
        pending = retry;
    }
    tx.commit().await?;

    // 4. Stored bytes.
    if let Some(media) = media {
        let mut removed_keys = HashSet::new();
        for (key, thumbs) in &objects {
            let thumbs = thumbs
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str());
            for k in thumbs.chain(std::iter::once(key.as_str())) {
                match media.storage.delete(k).await {
                    Ok(()) => report.stored_objects_removed += 1,
                    Err(e) => {
                        tracing::warn!(key = %k, error = %e, "could not remove a stored object")
                    }
                }
            }
            removed_keys.insert(key.clone());
        }
        for src in file_srcs {
            let Some(key) = media.key_from_src(&src) else {
                continue;
            };
            if removed_keys.contains(&key) {
                continue;
            }
            let in_use: bool = sqlx::query_scalar(
                r#"SELECT EXISTS (SELECT 1 FROM task_files WHERE src = $1)
                       OR EXISTS (SELECT 1 FROM deleted_task_files WHERE src = $1)
                       OR EXISTS (SELECT 1 FROM media_objects WHERE key = $2)"#,
            )
            .bind(&src)
            .bind(&key)
            .fetch_one(db)
            .await?;
            if !in_use {
                match media.storage.delete(&key).await {
                    Ok(()) => report.stored_objects_removed += 1,
                    Err(e) => {
                        tracing::warn!(key = %key, error = %e, "could not remove a stored file")
                    }
                }
                removed_keys.insert(key);
            }
        }
    }
    Ok(report)
}

/// Children before parents (Kahn's algorithm over the followed foreign keys
/// between doomed tables; self references don't count). Tables in a cycle
/// come last, in name order; the delete loop retries them.
fn delete_order(tables: &BTreeSet<String>, fks: &[&ForeignKey]) -> Vec<String> {
    // parent -> number of doomed child tables still to delete
    let mut children: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for fk in fks {
        if fk.child != fk.parent && tables.contains(&fk.child) && tables.contains(&fk.parent) {
            children
                .entry(fk.parent.as_str())
                .or_default()
                .insert(fk.child.as_str());
        }
    }
    let mut done: BTreeSet<&str> = BTreeSet::new();
    let mut order = Vec::new();
    loop {
        let ready: Vec<&str> = tables
            .iter()
            .map(String::as_str)
            .filter(|t| !done.contains(t))
            .filter(|t| {
                children
                    .get(t)
                    .is_none_or(|c| c.iter().all(|c| done.contains(c)))
            })
            .collect();
        if ready.is_empty() {
            break;
        }
        for t in ready {
            done.insert(t);
            order.push(t.to_owned());
        }
    }
    order.extend(
        tables
            .iter()
            .filter(|t| !done.contains(t.as_str()))
            .cloned(),
    );
    order
}
