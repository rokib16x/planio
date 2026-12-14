//! `@`-mention search.

use serde::{Deserialize, Serialize};

use crate::{Result, db::Db};

/// Mention kinds (`Mention.type`).
pub const TEAMMATE: i32 = 1;
pub const TASK: i32 = 2;
pub const PROJECT: i32 = 3;
pub const WORKSPACE: i32 = 4;

/// Default and largest number of results.
pub const DEFAULT_LIMIT: i64 = 10;
pub const MAX_LIMIT: i64 = 50;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Mention {
    pub id: String,
    pub project_id: String,
    #[sqlx(rename = "type")]
    #[serde(rename = "type")]
    pub kind: i32,
    pub text: String,
    pub title: String,
    pub subtitle: String,
    pub href: String,
    pub image: String,
    pub completed: bool,
}

/// Teammates, the workspace, its projects and its project tasks whose text
/// contains `query` (case-insensitive). Teammates match on their email
/// (`text`), and every kind also matches on its `title`, so teammates can be
/// found by name. Results come grouped by kind (teammates, workspace,
/// projects, tasks), then by title.
/// Projects and tasks the viewer may not see (private projects, the project
/// trash) are left out. The caller checks workspace membership.
pub async fn search(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    query: &str,
    limit: Option<i64>,
) -> Result<Vec<Mention>> {
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let rows = sqlx::query_as::<_, Mention>(
        r#"SELECT id, project_id, type, text, title, subtitle, href, image, completed FROM (
             SELECT t.id, t.name AS title, t.name AS subtitle, t.email AS text, '' AS href, '' AS image,
                    false AS completed, 1 AS type, '' AS project_id, 0 AS ord
               FROM teammates t
              WHERE t.id IN (
                    SELECT wt.teammate_id FROM workspace_teammates wt WHERE wt.workspace_id = $1
                    UNION
                    SELECT pt.teammate_id FROM project_teammates pt
                      JOIN projects p ON p.id = pt.project_id WHERE p.workspace_id = $1)
             UNION
             SELECT w.id, w.name, '', w.name, '', '', false, 4, '', 1
               FROM workspaces w WHERE w.id = $1
             UNION
             SELECT p.id, p.name, '', p.name, '', '', false, 3, p.id, 2
               FROM projects p WHERE p.workspace_id = $1 AND planio_project_visible(p.id, $4)
             UNION
             SELECT pt.id, tk.name, p.name, tk.name, '', '', tk.completed, 2, p.id, 3
               FROM project_tasks pt
               JOIN projects p ON p.id = pt.project_id
               JOIN tasks tk ON tk.id = pt.task_id
              WHERE p.workspace_id = $1 AND planio_project_visible(p.id, $4)
                AND planio_task_visible(tk.id, $4)
           ) t1
           WHERE strpos(lower(t1.text), lower($2)) > 0 OR strpos(lower(t1.title), lower($2)) > 0
           ORDER BY ord, title, id
           LIMIT $3"#,
    )
    .bind(workspace_id)
    .bind(query)
    .bind(limit)
    .bind(viewer)
    .fetch_all(db)
    .await?;
    Ok(rows)
}
