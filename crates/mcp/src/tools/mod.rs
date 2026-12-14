//! MCP tools. Every tool runs GraphQL in-process as the caller (see
//! [`PlanioMcp::gql`]); read tools are marked `read_only_hint` and are the
//! only ones listed for read-only tokens.

mod automation;
mod fields;
mod integrations;
mod notify;
pub(crate) mod read;
mod write;

use std::collections::HashMap;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveTime, TimeZone, Utc};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Value, json};

use crate::{
    PlanioMcp, Principal,
    markdown::{self, Mentionable},
};

pub(crate) type ToolResult = Result<CallToolResult, rmcp::ErrorData>;

/// A tool-level error the caller sees.
pub(crate) fn error(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.into())])
}

/// Turn a tool body's result into a tool response (pretty JSON on success).
pub(crate) fn done(result: Result<Value, String>) -> ToolResult {
    Ok(match result {
        Ok(v) => CallToolResult::success(vec![ContentBlock::text(
            serde_json::to_string_pretty(&v).unwrap_or_default(),
        )]),
        Err(e) => error(e),
    })
}

/// A request id for mutations: open browser tabs use their own ids, so they
/// all receive the change.
pub(crate) fn request_id() -> String {
    planio_core::id::new_id("mcp-")
}

/// `data.a.b.c` as a string (empty when missing).
pub(crate) fn s(v: &Value, path: &str) -> String {
    path.split('.')
        .try_fold(v, |acc, k| acc.get(k))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Nodes of a relay connection.
pub(crate) fn nodes(conn: &Value) -> Vec<Value> {
    conn.get("edges")
        .and_then(Value::as_array)
        .map(|edges| {
            edges
                .iter()
                .filter_map(|e| e.get("node").cloned())
                .collect()
        })
        .unwrap_or_default()
}

/// Empty strings (the API's "null" for optional ids/times) become `null`.
pub(crate) fn opt(v: &Value) -> Value {
    match v {
        Value::String(s) if s.is_empty() => Value::Null,
        other => other.clone(),
    }
}

/// A due date (`YYYY-MM-DD`, end of that day) and optional time (`HH:MM`) in
/// a UTC offset, as the API's UTC timestamps `(dueDate, dueTime)`.
pub(crate) fn due_to_utc(
    date: &str,
    time: Option<&str>,
    utc_offset: Option<&str>,
) -> Result<(String, Option<String>), String> {
    let date = NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d")
        .map_err(|_| format!("due_date must be YYYY-MM-DD, got `{date}`"))?;
    let offset = parse_offset(utc_offset.unwrap_or("+00:00"))?;
    let at = |t: NaiveTime| -> Result<String, String> {
        offset
            .from_local_datetime(&date.and_time(t))
            .single()
            .map(|d| {
                d.with_timezone(&Utc)
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            })
            .ok_or_else(|| "invalid date".to_owned())
    };
    let end_of_day = at(NaiveTime::from_hms_opt(23, 59, 59).expect("valid time"))?;
    let time = match time.map(str::trim).filter(|t| !t.is_empty()) {
        None => None,
        Some(t) => Some(at(NaiveTime::parse_from_str(t, "%H:%M")
            .map_err(|_| format!("due_time must be HH:MM (24h), got `{t}`"))?)?),
    };
    Ok((end_of_day, time))
}

pub(crate) fn parse_offset(s: &str) -> Result<FixedOffset, String> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("z") || s.eq_ignore_ascii_case("utc") {
        return Ok(FixedOffset::east_opt(0).expect("zero offset"));
    }
    let bad = || format!("utc_offset must look like +06:00 or -05:30, got `{s}`");
    let (sign, rest) = match s.as_bytes().first() {
        Some(b'+') => (1, &s[1..]),
        Some(b'-') => (-1, &s[1..]),
        _ => return Err(bad()),
    };
    let (h, m) = rest.split_once(':').unwrap_or((rest, "0"));
    let h: i32 = h.parse().map_err(|_| bad())?;
    let m: i32 = m.parse().map_err(|_| bad())?;
    FixedOffset::east_opt(sign * (h * 3600 + m * 60)).ok_or_else(bad)
}

/// `YYYY-MM-DD` → the UTC instant bounds of that whole day (in `offset`).
pub(crate) fn day_bounds(date: &str, offset: &FixedOffset, end: bool) -> Result<String, String> {
    let d = NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d")
        .map_err(|_| format!("dates must be YYYY-MM-DD, got `{date}`"))?;
    let t = if end {
        NaiveTime::from_hms_opt(23, 59, 59)
    } else {
        NaiveTime::from_hms_opt(0, 0, 0)
    }
    .expect("valid time");
    offset
        .from_local_datetime(&d.and_time(t))
        .single()
        .map(|x| {
            x.with_timezone(&Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        })
        .ok_or_else(|| "invalid date".into())
}

/// The calendar day of a UTC timestamp in `offset` (`""` when empty).
pub(crate) fn local_day(ts: &str, offset: &FixedOffset) -> String {
    DateTime::parse_from_rfc3339(ts)
        .map(|t| t.with_timezone(offset).format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// A workspace teammate.
#[derive(Debug, Clone)]
pub(crate) struct Person {
    pub id: String,
    pub name: String,
    pub email: String,
}

impl Person {
    pub fn json(&self) -> Value {
        json!({ "id": self.id, "name": self.name, "email": self.email })
    }
}

const TASK_WORKSPACE_SQL: &str = r#"
WITH RECURSIVE chain(id, depth) AS (
  SELECT $1::varchar, 0
  UNION ALL
  SELECT t.task_parent_id, c.depth + 1 FROM tasks t JOIN chain c ON t.id = c.id
  WHERE t.task_parent_id IS NOT NULL AND t.task_parent_id <> '' AND c.depth < 32
)
SELECT ws FROM (
  SELECT tt.workspace_id AS ws, c.depth FROM chain c JOIN teammate_tasks tt ON tt.task_id = c.id
  UNION ALL
  SELECT p.workspace_id, c.depth FROM chain c
    JOIN project_tasks pt ON pt.task_id = c.id JOIN projects p ON p.id = pt.project_id
  UNION ALL
  SELECT d.workspace_id, c.depth FROM chain c JOIN deleted_tasks d ON d.task_id = c.id
) x ORDER BY depth LIMIT 1"#;

impl PlanioMcp {
    /// Run a GraphQL document as the caller; `data` or the error messages.
    pub(crate) async fn gql(
        &self,
        c: &Principal,
        query: &str,
        vars: Value,
    ) -> Result<Value, String> {
        let mut req = async_graphql::Request::new(query)
            .variables(async_graphql::Variables::from_json(vars))
            .data(c.viewer());
        if let Some(t) = &c.token {
            req = req.data(t.clone());
        }
        let res = self.state.schema.execute(req).await;
        if !res.errors.is_empty() {
            return Err(res
                .errors
                .iter()
                .map(|e| e.message.clone())
                .collect::<Vec<_>>()
                .join("; "));
        }
        res.data.into_json().map_err(|e| e.to_string())
    }

    /// The caller's workspaces: `[{id, name, role, isOwner}]`.
    pub(crate) async fn workspaces(&self, c: &Principal) -> Result<Vec<Value>, String> {
        let d = self
            .gql(
                c,
                "query($me: ID!) { workspaceTeammates(where: {teammateID: $me}) { edges { node { role isOwner workspace { id name } } } } }",
                json!({ "me": c.teammate_id }),
            )
            .await?;
        Ok(nodes(&d["workspaceTeammates"])
            .into_iter()
            .map(|n| {
                json!({
                    "id": n["workspace"]["id"], "name": n["workspace"]["name"],
                    "role": n["role"], "isOwner": n["isOwner"],
                })
            })
            .collect())
    }

    /// The given workspace (after a membership check), or the caller's only one.
    pub(crate) async fn workspace(
        &self,
        c: &Principal,
        ws: Option<&str>,
    ) -> Result<String, String> {
        let mine = self.workspaces(c).await?;
        match ws.map(str::trim).filter(|w| !w.is_empty()) {
            Some(id) => {
                if mine.iter().any(|w| w["id"] == id) {
                    Ok(id.to_owned())
                } else {
                    Err(format!("you are not a member of workspace {id}"))
                }
            }
            None => match mine.as_slice() {
                [only] => Ok(s(only, "id")),
                [] => Err("you don't belong to any workspace".into()),
                many => Err(format!(
                    "you belong to several workspaces; pass workspace_id (one of: {})",
                    many.iter()
                        .map(|w| format!("{} \"{}\"", s(w, "id"), s(w, "name")))
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            },
        }
    }

    /// The workspace a task belongs to (through its placements, its parents
    /// or the trash), checked against the caller's memberships.
    pub(crate) async fn task_workspace(
        &self,
        c: &Principal,
        task_id: &str,
    ) -> Result<String, String> {
        let ws: Option<String> = sqlx::query_scalar(TASK_WORKSPACE_SQL)
            .bind(task_id)
            .fetch_optional(&self.state.db)
            .await
            .map_err(|_| "could not look the task up".to_owned())?;
        let not_found = || format!("task {task_id} not found");
        let ws = ws.ok_or_else(not_found)?;
        let mine = self.workspaces(c).await?;
        if mine.iter().any(|w| w["id"] == ws.as_str()) {
            Ok(ws)
        } else {
            Err(not_found())
        }
    }

    /// A project the caller can see: `(workspaceId, project json)`.
    pub(crate) async fn project(
        &self,
        c: &Principal,
        project_id: &str,
    ) -> Result<(String, Value), String> {
        let d = self
            .gql(
                c,
                "query($id: ID!) { project(where: {id: $id}) { id name workspaceId dueDate description descriptionTitle createdBy createdAt } }",
                json!({ "id": project_id }),
            )
            .await?;
        let p = d["project"].clone();
        if p.is_null() {
            return Err(format!("project {project_id} not found"));
        }
        let ws = s(&p, "workspaceId");
        let mine = self.workspaces(c).await?;
        if !mine.iter().any(|w| w["id"] == ws.as_str()) {
            return Err(format!("project {project_id} not found"));
        }
        Ok((ws, p))
    }

    pub(crate) async fn people(&self, c: &Principal, ws: &str) -> Result<Vec<Person>, String> {
        let d = self
            .gql(
                c,
                "query($ws: ID!) { workspaceTeammates(where: {workspaceID: $ws}) { edges { node { teammate { id name email } } } } }",
                json!({ "ws": ws }),
            )
            .await?;
        Ok(nodes(&d["workspaceTeammates"])
            .into_iter()
            .map(|n| Person {
                id: s(&n, "teammate.id"),
                name: s(&n, "teammate.name"),
                email: s(&n, "teammate.email"),
            })
            .collect())
    }

    /// Resolve `me`, a teammate id, an email or a (unique) name.
    pub(crate) async fn person(
        &self,
        c: &Principal,
        ws: &str,
        who: &str,
    ) -> Result<Person, String> {
        let who = who.trim().trim_start_matches('@');
        let people = self.people(c, ws).await?;
        if who.eq_ignore_ascii_case("me") {
            return people
                .into_iter()
                .find(|p| p.id == c.teammate_id)
                .ok_or_else(|| "you are not a member of this workspace".into());
        }
        let lower = who.to_lowercase();
        let exact: Vec<&Person> = people
            .iter()
            .filter(|p| {
                p.id == who || p.email.to_lowercase() == lower || p.name.to_lowercase() == lower
            })
            .collect();
        let found: Vec<&Person> = if exact.is_empty() {
            people
                .iter()
                .filter(|p| {
                    p.name.to_lowercase().contains(&lower)
                        || p.email.to_lowercase().contains(&lower)
                })
                .collect()
        } else {
            exact
        };
        match found.as_slice() {
            [one] => Ok((*one).clone()),
            [] => Err(format!(
                "no teammate matches `{who}` in this workspace (use list_teammates)"
            )),
            many => Err(format!(
                "`{who}` matches several teammates: {}",
                many.iter()
                    .map(|p| format!("{} <{}> ({})", p.name, p.email, p.id))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }

    /// Mention candidates for Markdown conversion.
    pub(crate) async fn mentionables(
        &self,
        c: &Principal,
        ws: &str,
    ) -> Result<Vec<Mentionable>, String> {
        Ok(self
            .people(c, ws)
            .await?
            .into_iter()
            .map(|p| {
                let first = p
                    .name
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                let local = p.email.split('@').next().unwrap_or_default().to_owned();
                Mentionable {
                    id: p.id,
                    names: vec![p.name, first, p.email, local],
                }
            })
            .collect())
    }

    /// Markdown → ProseMirror with @mentions of the workspace's teammates.
    pub(crate) async fn doc(&self, c: &Principal, ws: &str, md: &str) -> Result<Value, String> {
        let people = self.mentionables(c, ws).await?;
        Ok(markdown::to_doc(md, &people))
    }

    /// ProseMirror → Markdown, naming mentioned teammates.
    pub(crate) fn md(&self, doc: &Value, names: &HashMap<String, String>) -> String {
        markdown::to_markdown(doc, &|id, _| names.get(id).cloned())
    }

    /// A tag id of the workspace by id or name (created when `create` and missing).
    pub(crate) async fn tag(
        &self,
        c: &Principal,
        ws: &str,
        tag: &str,
        create: bool,
    ) -> Result<Value, String> {
        let tag = tag.trim().trim_start_matches('#');
        if tag.is_empty() {
            return Err("tag name is empty".into());
        }
        let d = self
            .gql(
                c,
                "query($ws: ID!) { workspaceTags(workspaceId: $ws) { id name } }",
                json!({ "ws": ws }),
            )
            .await?;
        let tags = d["workspaceTags"].as_array().cloned().unwrap_or_default();
        if let Some(t) = tags
            .iter()
            .find(|t| t["id"] == tag || s(t, "name").eq_ignore_ascii_case(tag))
        {
            return Ok(t.clone());
        }
        if !create {
            return Err(format!("no tag `{tag}` in this workspace"));
        }
        let d = self
            .gql(
                c,
                "mutation($input: CreateTagInput!) { createTag(input: $input) { id name } }",
                json!({ "input": { "name": tag, "workspaceId": ws, "requestId": request_id() } }),
            )
            .await?;
        Ok(d["createTag"].clone())
    }

    /// Priority id by name (`low`, `medium`, `high`); `none` clears.
    pub(crate) async fn priority(
        &self,
        c: &Principal,
        name: &str,
    ) -> Result<Option<String>, String> {
        let name = name.trim();
        if name.is_empty() || name.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        let d = self
            .gql(
                c,
                "{ taskPriorities { edges { node { id name priorityType } } } }",
                json!({}),
            )
            .await?;
        nodes(&d["taskPriorities"])
            .into_iter()
            .find(|p| {
                s(p, "name").eq_ignore_ascii_case(name)
                    || s(p, "priorityType").eq_ignore_ascii_case(name)
            })
            .map(|p| Some(s(&p, "id")))
            .ok_or_else(|| format!("priority must be low, medium, high or none (got `{name}`)"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_dates() {
        let (d, t) = due_to_utc("2026-11-21", Some("09:30"), Some("+06:00")).unwrap();
        assert_eq!(d, "2026-11-21T17:59:59Z");
        assert_eq!(t.as_deref(), Some("2026-11-21T03:30:00Z"));
        assert!(due_to_utc("21/11/2026", None, None).is_err());
        assert!(parse_offset("+0x").is_err());
        let off = parse_offset("-05:00").unwrap();
        assert_eq!(local_day("2026-11-22T03:00:00Z", &off), "2026-11-21");
        assert_eq!(
            day_bounds("2026-11-21", &off, false).unwrap(),
            "2026-11-21T05:00:00Z"
        );
    }
}
