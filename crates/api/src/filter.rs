//! SQL building for `*WhereInput` filters.

use sqlx::{Postgres, QueryBuilder};

/// A filter that can append a boolean SQL expression for rows of `alias`.
pub trait SqlFilter {
    /// Push a parenthesised boolean expression (never empty; use `TRUE`).
    /// `viewer` is the signed-in teammate: `hasX` / `hasXWith` subqueries over
    /// project-scoped tables only see rows visible to them, so a filter can't
    /// reveal that a hidden related row exists.
    fn push_sql(&self, qb: &mut QueryBuilder<Postgres>, alias: &str, viewer: &str);
}

/// Push `a AND b AND ...` (or `TRUE` when empty).
pub fn push_all<'f, F: SqlFilter + 'f>(
    qb: &mut QueryBuilder<Postgres>,
    alias: &str,
    filters: impl IntoIterator<Item = &'f F>,
    joiner: &str,
    empty: &str,
    viewer: &str,
) {
    let mut any = false;
    qb.push("(");
    for f in filters {
        if any {
            qb.push(joiner);
        }
        f.push_sql(qb, alias, viewer);
        any = true;
    }
    if !any {
        qb.push(empty);
    }
    qb.push(")");
}

/// Escape `%`/`_` for LIKE patterns.
pub fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}
