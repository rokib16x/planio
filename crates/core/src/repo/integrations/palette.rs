//! Command palette search and recent items.
//!
//! [`search`] finds tasks, projects, people, portfolios, goals, the viewer's
//! saved searches and docs of a workspace whose names contain the query's
//! characters in order (SQL pre-filter, [`crate::fuzzy::like_pattern`]), then
//! ranks them with [`crate::fuzzy::score`]. Privacy is the same as everywhere
//! else: only members of the workspace may search it; tasks must pass
//! `planio_task_visible` and be placed in a project the viewer may see or in
//! the viewer's own My Tasks; projects and project docs must pass
//! `planio_project_visible` (private projects of others and the trash never
//! show up). Recent items are re-checked the same way when read, so an item
//! that became private disappears from the list.

use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    db::Db,
    fuzzy,
    id::new_id,
    repo::{collab::roles::Role, collab::roles::require_role},
};

/// One palette entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PaletteItem {
    /// `task`, `project`, `person`, `portfolio`, `goal`, `saved_search`, `doc`.
    pub kind: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    /// Where selecting the item goes (an app path).
    pub href: String,
    pub completed: bool,
    /// The project the item belongs to (tasks, project docs), else empty.
    pub project_id: String,
    pub score: i32,
}

pub const KINDS: &[&str] = &[
    "task",
    "project",
    "person",
    "portfolio",
    "goal",
    "saved_search",
    "doc",
];

/// Candidates fetched per kind before ranking.
const CANDIDATES: i64 = 60;

#[derive(sqlx::FromRow)]
struct Row {
    kind: String,
    id: String,
    title: String,
    subtitle: String,
    href: String,
    completed: bool,
    project_id: String,
}

/// The rows for every kind (or one item with `only_id`), visible to `viewer`.
/// `$1` workspace, `$2` viewer, `$3` LIKE pattern, `$4` limit per kind,
/// `$5` only this id (or NULL), `$6` the query (lower-case, no spaces): rows
/// containing it are fetched first.
const SEARCH_SQL: &str = r#"
(SELECT 'project' AS kind, p.id, p.name AS title,
        CASE WHEN p.archived_at IS NOT NULL THEN 'Archived project' ELSE 'Project' END AS subtitle,
        '/projects/' || p.id AS href, false AS completed, p.id AS project_id
   FROM projects p
  WHERE p.workspace_id = $1 AND planio_project_visible(p.id, $2)
    AND lower(p.name) LIKE $3 AND ($5::text IS NULL OR p.id = $5)
  ORDER BY strpos(lower(p.name), $6) = 0, p.archived_at IS NOT NULL, length(p.name) LIMIT $4)
UNION ALL
(SELECT kind, id, title, subtitle, href, completed, project_id FROM (
 SELECT DISTINCT ON (t.id) 'task' AS kind, t.id, t.name AS title, COALESCE(p.name, 'My Tasks') AS subtitle,
        CASE WHEN p.id IS NULL THEN '/my_tasks/task/' || t.id ELSE '/projects/' || p.id || '/task/' || t.id END AS href,
        t.completed, COALESCE(p.id, '') AS project_id
   FROM tasks t
   LEFT JOIN project_tasks pt ON pt.task_id = t.id
   LEFT JOIN projects p ON p.id = pt.project_id AND p.workspace_id = $1 AND planio_project_visible(p.id, $2)
  WHERE lower(t.name) LIKE $3 AND ($5::text IS NULL OR t.id = $5)
    AND (p.id IS NOT NULL OR EXISTS (
          SELECT 1 FROM teammate_tasks tt
           WHERE tt.task_id = t.id AND tt.teammate_id = $2 AND tt.workspace_id = $1))
    AND planio_task_visible(t.id, $2)
  ORDER BY t.id, p.id NULLS LAST) x
  ORDER BY strpos(lower(title), $6) = 0, completed, length(title) LIMIT $4)
UNION ALL
(SELECT 'person', tm.id, tm.name, tm.email, '/search?q=' || tm.name, false, ''
   FROM teammates tm JOIN workspace_teammates wt ON wt.teammate_id = tm.id AND wt.workspace_id = $1
  WHERE (lower(tm.name) LIKE $3 OR lower(tm.email) LIKE $3) AND ($5::text IS NULL OR tm.id = $5)
  ORDER BY strpos(lower(tm.name), $6) = 0, length(tm.name) LIMIT $4)
UNION ALL
(SELECT 'portfolio', po.id, po.name, 'Portfolio', '/portfolios/' || po.id, false, ''
   FROM portfolios po
  WHERE po.workspace_id = $1 AND lower(po.name) LIKE $3 AND ($5::text IS NULL OR po.id = $5)
  ORDER BY strpos(lower(po.name), $6) = 0, length(po.name) LIMIT $4)
UNION ALL
(SELECT 'goal', g.id, g.name, 'Goal', '/goals/' || g.id, g.status IN ('ACHIEVED', 'PARTIAL', 'MISSED', 'DROPPED'), ''
   FROM goals g
  WHERE g.workspace_id = $1 AND lower(g.name) LIKE $3 AND ($5::text IS NULL OR g.id = $5)
  ORDER BY strpos(lower(g.name), $6) = 0, length(g.name) LIMIT $4)
UNION ALL
(SELECT 'saved_search', s.id, s.name, 'Saved search', '/search?saved=' || s.id, false, ''
   FROM saved_searches s
  WHERE s.workspace_id = $1 AND s.teammate_id = $2 AND lower(s.name) LIKE $3
    AND ($5::text IS NULL OR s.id = $5)
  LIMIT $4)
UNION ALL
(SELECT 'doc', d.id, CASE WHEN d.title = '' THEN 'Untitled doc' ELSE d.title END,
        COALESCE(p.name || ' · Doc', 'Workspace doc'),
        CASE WHEN d.project_id IS NULL THEN '/docs?doc=' || d.id
             ELSE '/projects/' || d.project_id || '/docs?doc=' || d.id END,
        false, COALESCE(d.project_id, '')
   FROM docs d LEFT JOIN projects p ON p.id = d.project_id
  WHERE d.workspace_id = $1
    AND (d.project_id IS NULL OR planio_project_visible(d.project_id, $2))
    AND lower(CASE WHEN d.title = '' THEN 'Untitled doc' ELSE d.title END) LIKE $3
    AND ($5::text IS NULL OR d.id = $5)
  ORDER BY strpos(lower(d.title), $6) = 0, length(d.title) LIMIT $4)
"#;

async fn rows(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    pattern: &str,
    per_kind: i64,
    only_id: Option<&str>,
    query: &str,
) -> Result<Vec<Row>> {
    let compact: String = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    Ok(sqlx::query_as(SEARCH_SQL)
        .bind(workspace_id)
        .bind(viewer)
        .bind(pattern)
        .bind(per_kind)
        .bind(only_id)
        .bind(compact)
        .fetch_all(db)
        .await?)
}

fn item(r: Row, score: i32) -> PaletteItem {
    PaletteItem {
        kind: r.kind,
        id: r.id,
        title: r.title,
        subtitle: r.subtitle,
        href: r.href,
        completed: r.completed,
        project_id: r.project_id,
        score,
    }
}

/// Search the workspace (see the module docs). `kinds` limits the kinds
/// (empty: all). Results are ranked best first; completed tasks and goals
/// rank a little lower.
pub async fn search(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    query: &str,
    kinds: &[String],
    limit: usize,
) -> Result<Vec<PaletteItem>> {
    require_role(db, viewer, workspace_id, Role::Guest)
        .await
        .map_err(|_| Error::NotFound(format!("workspaces {workspace_id}")))?;
    let query: String = query.chars().take(100).collect();
    if query.trim().is_empty() {
        return Ok(vec![]);
    }
    let found = rows(
        db,
        viewer,
        workspace_id,
        &fuzzy::like_pattern(&query),
        CANDIDATES,
        None,
        &query,
    )
    .await?;
    let mut items: Vec<PaletteItem> = found
        .into_iter()
        .filter(|r| kinds.is_empty() || kinds.contains(&r.kind))
        .filter_map(|r| {
            let best = fuzzy::score(&query, &r.title).or_else(|| {
                // People also match by email.
                (r.kind == "person")
                    .then(|| fuzzy::score(&query, &r.subtitle).map(|s| s - 5))
                    .flatten()
            })?;
            let penalty = if r.completed { 15 } else { 0 };
            Some(item(r, best - penalty))
        })
        .collect();
    items.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.title.len().cmp(&b.title.len()))
            .then_with(|| a.id.cmp(&b.id))
    });
    items.truncate(limit.clamp(1, 100));
    Ok(items)
}

/// Remember that the viewer opened an item (kept: the latest 50 per workspace).
pub async fn record_recent(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    kind: &str,
    target_id: &str,
) -> Result<()> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    if !KINDS.contains(&kind) {
        return Err(Error::Invalid(format!("unknown kind {kind:?}")));
    }
    let target: String = target_id.chars().take(255).collect();
    sqlx::query(
        r#"INSERT INTO palette_recent_items (id, teammate_id, workspace_id, kind, target_id)
           VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT (teammate_id, workspace_id, kind, target_id) DO UPDATE SET visited_at = now()"#,
    )
    .bind(new_id("0IR"))
    .bind(viewer)
    .bind(workspace_id)
    .bind(kind)
    .bind(&target)
    .execute(db)
    .await?;
    sqlx::query(
        r#"DELETE FROM palette_recent_items WHERE id IN (
             SELECT id FROM palette_recent_items WHERE teammate_id = $1 AND workspace_id = $2
             ORDER BY visited_at DESC OFFSET 50)"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .execute(db)
    .await?;
    Ok(())
}

/// The viewer's recent items, newest first, re-checked for visibility (items
/// that are gone or hidden now are skipped).
pub async fn recent(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    limit: usize,
) -> Result<Vec<PaletteItem>> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    let recents: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT kind, target_id FROM palette_recent_items
           WHERE teammate_id = $1 AND workspace_id = $2 ORDER BY visited_at DESC LIMIT 50"#,
    )
    .bind(viewer)
    .bind(workspace_id)
    .fetch_all(db)
    .await?;
    let mut out = Vec::new();
    for (kind, id) in recents {
        if out.len() >= limit {
            break;
        }
        let found = rows(db, viewer, workspace_id, "%", 1, Some(&id), "").await?;
        if let Some(r) = found.into_iter().find(|r| r.kind == kind) {
            out.push(item(r, 0));
        }
    }
    Ok(out)
}
