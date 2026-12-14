//! Workspace messages: threads (a title and a rich-text body) with replies,
//! likes and @mentions. Members start threads; everyone (guests too) replies
//! and likes; authors edit their own messages; authors and admins delete.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    prefix,
    roles::{Role, require_role},
};
use crate::{Error, Result, db::Db};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MessageRow {
    pub id: String,
    pub workspace_id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub body: Value,
    pub author_id: String,
    pub edited: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    #[serde(flatten)]
    pub row: MessageRow,
    pub like_teammate_ids: Vec<String>,
    pub reply_count: i64,
    pub last_activity_at: DateTime<Utc>,
    pub mention_ids: Vec<String>,
}

const COLS: &str = "m.id, m.workspace_id, m.parent_id, m.title, m.body, m.author_id, m.edited, m.created_at, m.updated_at";

async fn assemble(db: &Db, rows: Vec<MessageRow>) -> Result<Vec<Message>> {
    let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let likes: Vec<(String, String)> = sqlx::query_as(
        "SELECT message_id, teammate_id FROM workspace_message_likes WHERE message_id = ANY($1) ORDER BY created_at, teammate_id",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    let replies: Vec<(String, i64, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT parent_id, count(*), max(created_at) FROM workspace_messages WHERE parent_id = ANY($1) GROUP BY parent_id",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let like_teammate_ids = likes
                .iter()
                .filter(|(m, _)| *m == row.id)
                .map(|(_, t)| t.clone())
                .collect();
            let (reply_count, last) = replies
                .iter()
                .find(|(p, _, _)| *p == row.id)
                .map(|(_, n, l)| (*n, *l))
                .unwrap_or((0, None));
            Message {
                like_teammate_ids,
                reply_count,
                last_activity_at: last.map_or(row.created_at, |l| l.max(row.created_at)),
                mention_ids: super::mentioned_teammates(&row.body),
                row,
            }
        })
        .collect())
}

/// The workspace's threads, most recently active first (members only).
pub async fn threads(db: &Db, viewer: &str, workspace_id: &str) -> Result<Vec<Message>> {
    require_role(db, viewer, workspace_id, Role::Guest).await?;
    let rows: Vec<MessageRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT {COLS} FROM workspace_messages m
           WHERE m.workspace_id = $1 AND m.parent_id IS NULL
           ORDER BY GREATEST(m.created_at, COALESCE((SELECT max(r.created_at) FROM workspace_messages r WHERE r.parent_id = m.id), m.created_at)) DESC, m.id"#
    )))
    .bind(workspace_id)
    .fetch_all(db)
    .await?;
    assemble(db, rows).await
}

async fn row(db: &Db, id: &str) -> Result<MessageRow> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM workspace_messages m WHERE m.id = $1"
    )))
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| Error::NotFound(format!("message {id}")))
}

/// One message (members of its workspace).
pub async fn get(db: &Db, viewer: &str, id: &str) -> Result<Message> {
    let r = row(db, id).await?;
    require_role(db, viewer, &r.workspace_id, Role::Guest).await?;
    Ok(assemble(db, vec![r]).await?.remove(0))
}

/// A thread and its replies (oldest first).
pub async fn thread(db: &Db, viewer: &str, id: &str) -> Result<(Message, Vec<Message>)> {
    let root = get(db, viewer, id).await?;
    if root.row.parent_id.is_some() {
        return Err(Error::Invalid("not a thread".into()));
    }
    let rows: Vec<MessageRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM workspace_messages m WHERE m.parent_id = $1 ORDER BY m.created_at, m.id"
    )))
    .bind(id)
    .fetch_all(db)
    .await?;
    Ok((root, assemble(db, rows).await?))
}

fn check_body(body: &Value) -> Result<()> {
    if !body.is_object() {
        return Err(Error::Invalid("the message body must be a document".into()));
    }
    if super::doc_is_empty(body) {
        return Err(Error::Invalid("write a message first".into()));
    }
    Ok(())
}

/// Start a thread (`parent_id` None: members and up, needs a title) or reply
/// to one (any member, guests too).
pub async fn create(
    db: &Db,
    viewer: &str,
    workspace_id: &str,
    parent_id: Option<&str>,
    title: &str,
    body: &Value,
) -> Result<Message> {
    let title = match parent_id {
        None => {
            require_role(db, viewer, workspace_id, Role::Member).await?;
            super::clean_name(title, "the title")?
        }
        Some(p) => {
            require_role(db, viewer, workspace_id, Role::Guest).await?;
            let parent = row(db, p).await?;
            if parent.workspace_id != workspace_id || parent.parent_id.is_some() {
                return Err(Error::Invalid(
                    "replies go to a thread of this workspace".into(),
                ));
            }
            String::new()
        }
    };
    check_body(body)?;
    let id = super::new_id(prefix::MESSAGE);
    sqlx::query(
        "INSERT INTO workspace_messages (id, workspace_id, parent_id, title, body, author_id) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(&id)
    .bind(workspace_id)
    .bind(parent_id)
    .bind(title)
    .bind(body)
    .bind(viewer)
    .execute(db)
    .await?;
    get(db, viewer, &id).await
}

/// Edit your own message.
pub async fn update(
    db: &Db,
    viewer: &str,
    id: &str,
    title: Option<&str>,
    body: Option<&Value>,
) -> Result<Message> {
    let r = row(db, id).await?;
    require_role(db, viewer, &r.workspace_id, Role::Guest).await?;
    if r.author_id != viewer {
        return Err(Error::Forbidden);
    }
    let title = match (title, &r.parent_id) {
        (Some(t), None) => Some(super::clean_name(t, "the title")?),
        _ => None,
    };
    if let Some(b) = body {
        check_body(b)?;
    }
    sqlx::query(
        "UPDATE workspace_messages SET title = COALESCE($2, title), body = COALESCE($3, body), edited = true, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(title)
    .bind(body)
    .execute(db)
    .await?;
    get(db, viewer, id).await
}

/// Delete a message (its author or an admin); a thread takes its replies along.
pub async fn delete(db: &Db, viewer: &str, id: &str) -> Result<MessageRow> {
    let r = row(db, id).await?;
    let role = require_role(db, viewer, &r.workspace_id, Role::Guest).await?;
    if r.author_id != viewer && !role.is_admin() {
        return Err(Error::Forbidden);
    }
    sqlx::query("DELETE FROM workspace_messages WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(r)
}

/// Like (`liked`) or unlike a message.
pub async fn set_like(db: &Db, viewer: &str, id: &str, liked: bool) -> Result<Message> {
    let r = row(db, id).await?;
    require_role(db, viewer, &r.workspace_id, Role::Guest).await?;
    if liked {
        sqlx::query("INSERT INTO workspace_message_likes (message_id, teammate_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(id)
            .bind(viewer)
            .execute(db)
            .await?;
    } else {
        sqlx::query(
            "DELETE FROM workspace_message_likes WHERE message_id = $1 AND teammate_id = $2",
        )
        .bind(id)
        .bind(viewer)
        .execute(db)
        .await?;
    }
    get(db, viewer, id).await
}
