//! Workspace collaboration and administration (migration `0009_collab.sql`):
//!
//! - [`roles`]: workspace roles (Owner / Admin / Member / Guest) and the checks
//!   every collab write runs;
//! - [`admin`]: members, role changes, invites, leave / remove, create, delete
//!   (soft, 30-day restore) and usage stats;
//! - [`portfolios`], [`goals`], [`search`] (advanced task search + saved searches
//!   and the workspace calendar), [`messages`] (workspace message threads) and
//!   [`inbox`] (read state, archive all).
//!
//! Row structs here are hand-written (these tables are not in
//! `models/generated.rs`). Every function checks membership / role itself and
//! writes in one transaction.

pub mod admin;
pub mod goals;
pub mod inbox;
pub mod messages;
pub mod portfolios;
pub mod roles;
pub mod search;

pub use roles::{Role, require_role, role_of};

use serde_json::Value;

/// A new id for a collab table (`0K?` + ULID).
pub(crate) fn new_id(prefix: &str) -> String {
    crate::id::new_id(prefix)
}

/// Id prefixes of the collab tables.
pub mod prefix {
    pub const PORTFOLIO: &str = "0KA";
    pub const GOAL: &str = "0KB";
    pub const GOAL_UPDATE: &str = "0KC";
    pub const SAVED_SEARCH: &str = "0KD";
    pub const MESSAGE: &str = "0KE";
    pub const INVITE: &str = "0KF";
}

/// SQL for the ids of the tasks a teammate (`$2`) can see in a workspace (`$1`):
/// tasks of the workspace's projects they may see (private projects, the
/// trash: `planio_task_visible`), plus their own My Tasks.
pub const VISIBLE_TASKS: &str = r#"
    SELECT pt.task_id FROM project_tasks pt
      JOIN projects p ON p.id = pt.project_id
     WHERE p.workspace_id = $1 AND planio_task_visible(pt.task_id, $2)
    UNION
    SELECT tt.task_id FROM teammate_tasks tt
     WHERE tt.workspace_id = $1 AND tt.teammate_id = $2
"#;

/// Teammate ids mentioned in a ProseMirror document (`mention` nodes with
/// `mentionType` 1), deduplicated, in document order.
pub fn mentioned_teammates(doc: &Value) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        if v.get("type").and_then(Value::as_str) == Some("mention") {
            let attrs = v.get("attrs");
            let kind = attrs.and_then(|a| a.get("mentionType"));
            let is_teammate = match kind {
                Some(Value::String(s)) => s == "1",
                Some(Value::Number(n)) => n.as_i64() == Some(1),
                _ => false,
            };
            if is_teammate
                && let Some(id) = attrs
                    .and_then(|a| a.get("mentionId"))
                    .and_then(Value::as_str)
                && !out.iter().any(|x| x == id)
            {
                out.push(id.to_owned());
            }
        }
        if let Some(children) = v.get("content").and_then(Value::as_array) {
            for c in children {
                walk(c, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(doc, &mut out);
    out
}

/// Plain text of a ProseMirror document (for search and previews).
pub fn doc_text(doc: &Value) -> String {
    fn walk(v: &Value, out: &mut String) {
        if let Some(t) = v.get("text").and_then(Value::as_str) {
            out.push_str(t);
        }
        if let Some(children) = v.get("content").and_then(Value::as_array) {
            for c in children {
                walk(c, out);
            }
            if v.get("type").and_then(Value::as_str) == Some("paragraph") {
                out.push(' ');
            }
        }
    }
    let mut out = String::new();
    walk(doc, &mut out);
    out.trim().to_owned()
}

/// Whether a document has no text and no mentions.
pub fn doc_is_empty(doc: &Value) -> bool {
    doc_text(doc).is_empty() && mentioned_teammates(doc).is_empty()
}

/// A trimmed, non-empty name of at most 255 characters.
pub(crate) fn clean_name(name: &str, what: &str) -> crate::Result<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(crate::Error::Invalid(format!("{what} can't be empty")));
    }
    if n.chars().count() > 255 {
        return Err(crate::Error::Invalid(format!("{what} is too long")));
    }
    Ok(n.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mentions_and_text() {
        let doc = json!({"type": "doc", "content": [
            {"type": "paragraph", "content": [
                {"type": "text", "text": "Hi "},
                {"type": "mention", "attrs": {"mentionId": "0AC1", "mentionType": "1"}},
                {"type": "mention", "attrs": {"mentionId": "0BA1", "mentionType": "2"}},
                {"type": "mention", "attrs": {"mentionId": "0AC1", "mentionType": 1}}
            ]},
            {"type": "paragraph", "content": [{"type": "text", "text": "there"}]}
        ]});
        assert_eq!(mentioned_teammates(&doc), vec!["0AC1"]);
        assert_eq!(doc_text(&doc), "Hi  there");
        assert!(doc_is_empty(&json!({"type": "doc", "content": []})));
        assert!(!doc_is_empty(&doc));
    }
}
