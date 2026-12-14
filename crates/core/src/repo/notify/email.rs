//! Notification emails: what an email says (HTML + plain text, instant and
//! digest) and the signed one-click unsubscribe tokens. Sending is the API
//! crate's job (`planio_api::domains::notify::mail`).

use std::collections::HashMap;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::Notification;
use crate::{
    Result,
    db::Db,
    models::{
        EmailFrequency, InboxNotificationsPatch, PreferencesPatch,
        notification::{data_ids, headline, kind_label, status_label},
    },
};

/// A notification with the names an email needs.
#[derive(Debug, Clone)]
pub struct Item {
    pub notification: Notification,
    pub recipient_name: String,
    pub recipient_email: String,
    pub actor_names: Vec<String>,
    pub task_name: Option<String>,
    pub project_name: Option<String>,
    pub workspace_name: String,
}

/// Load names for notifications (one query per kind of name).
pub async fn load_items(db: &Db, rows: Vec<Notification>) -> Result<Vec<Item>> {
    let mut people: Vec<String> = Vec::new();
    let mut tasks: Vec<String> = Vec::new();
    let mut projects: Vec<String> = Vec::new();
    let mut workspaces: Vec<String> = Vec::new();
    for n in &rows {
        people.push(n.recipient_id.clone());
        people.extend(data_ids(&n.data, "actorIds"));
        people.extend(n.actor_id.clone());
        tasks.extend(n.task_id.clone());
        tasks.extend(data_ids(&n.data, "taskIds"));
        projects.extend(n.project_id.clone());
        workspaces.push(n.workspace_id.clone());
    }
    let people: HashMap<String, (String, String)> = sqlx::query_as::<_, (String, String, String)>(
        "SELECT id, name, email FROM teammates WHERE id = ANY($1)",
    )
    .bind(&people)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(id, name, email)| (id, (name, email)))
    .collect();
    let names = async |sql: &str, ids: &[String]| -> Result<HashMap<String, String>> {
        Ok(
            sqlx::query_as::<_, (String, String)>(sqlx::AssertSqlSafe(sql.to_owned()))
                .bind(ids)
                .fetch_all(db)
                .await?
                .into_iter()
                .collect(),
        )
    };
    let task_names = names("SELECT id, name FROM tasks WHERE id = ANY($1)", &tasks).await?;
    let project_names = names(
        "SELECT id, name FROM projects WHERE id = ANY($1)",
        &projects,
    )
    .await?;
    let workspace_names = names(
        "SELECT id, name FROM workspaces WHERE id = ANY($1)",
        &workspaces,
    )
    .await?;
    // The first project of each task, for context.
    let task_projects: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
        r#"SELECT DISTINCT ON (pt.task_id) pt.task_id, p.name FROM project_tasks pt
           JOIN projects p ON p.id = pt.project_id WHERE pt.task_id = ANY($1)
           ORDER BY pt.task_id, pt.created_at"#,
    )
    .bind(&tasks)
    .fetch_all(db)
    .await?
    .into_iter()
    .collect();
    Ok(rows
        .into_iter()
        .map(|n| {
            let (recipient_name, recipient_email) =
                people.get(&n.recipient_id).cloned().unwrap_or_default();
            let mut actor_ids = data_ids(&n.data, "actorIds");
            if actor_ids.is_empty() {
                actor_ids.extend(n.actor_id.clone());
            }
            let actor_names = actor_ids
                .iter()
                .rev()
                .filter_map(|id| people.get(id).map(|p| p.0.clone()))
                .collect();
            let first_task = n
                .task_id
                .clone()
                .or_else(|| data_ids(&n.data, "taskIds").into_iter().next());
            let task_name = first_task.as_ref().and_then(|t| task_names.get(t).cloned());
            let project_name = n
                .project_id
                .as_ref()
                .and_then(|p| project_names.get(p).cloned())
                .or_else(|| {
                    first_task
                        .as_ref()
                        .and_then(|t| task_projects.get(t).cloned())
                });
            Item {
                workspace_name: workspace_names
                    .get(&n.workspace_id)
                    .cloned()
                    .unwrap_or_default(),
                recipient_name,
                recipient_email,
                actor_names,
                task_name,
                project_name,
                notification: n,
            }
        })
        .collect())
}

/// Links an email points to.
#[derive(Debug, Clone)]
pub struct Links {
    /// The app's origin (`PUBLIC_URL`), without a trailing slash.
    pub base_url: String,
    /// One-click unsubscribe from this kind of email (`List-Unsubscribe`).
    pub unsubscribe: String,
    /// Unsubscribe from every notification email.
    pub unsubscribe_all: String,
}

/// A rendered email.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub subject: String,
    pub text: String,
    pub html: String,
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Where an entry opens in the app.
pub fn item_path(n: &Notification) -> String {
    if let Some(t) = n
        .task_id
        .clone()
        .or_else(|| data_ids(&n.data, "taskIds").into_iter().next())
    {
        return format!("/inbox/task/{t}");
    }
    if n.message_id.is_some() {
        return format!("/workspaces/{}/messages", n.workspace_id);
    }
    if let Some(p) = &n.project_id {
        return format!("/projects/{p}/overview");
    }
    "/inbox".into()
}

/// What an entry says: headline, subject line and an optional detail line.
pub fn describe(item: &Item) -> (String, String, Option<String>) {
    let n = &item.notification;
    let head = headline(&n.kind, &item.actor_names, n.event_count, &n.data);
    let target = item
        .task_name
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            n.data
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .or_else(|| item.project_name.clone())
        .unwrap_or_default();
    let subject = if target.is_empty() {
        head.clone()
    } else {
        format!("{head}: {target}")
    };
    let s = |k: &str| n.data.get(k).and_then(Value::as_str).unwrap_or_default();
    let detail = match n.kind.as_str() {
        "status_update" => Some(format!("{} — {}", status_label(s("status")), s("excerpt"))),
        "reminder" if !s("note").is_empty() => Some(s("note").to_owned()),
        "invite_accepted" => Some(format!("{} joined {}", s("email"), item.workspace_name)),
        _ if !s("excerpt").is_empty() => Some(format!("“{}”", s("excerpt"))),
        _ => None,
    };
    (head, subject, detail)
}

const FOOTER_STYLE: &str = "color:#6b7280;font-size:12px;line-height:18px";

fn html_page(title: &str, body: &str, links: &Links, reason: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>{title}</title></head>
<body style="margin:0;background:#f4f5f7;font-family:-apple-system,Segoe UI,Roboto,Helvetica,Arial,sans-serif;color:#1f2937">
<table role="presentation" width="100%" cellpadding="0" cellspacing="0"><tr><td align="center" style="padding:24px 12px">
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="max-width:560px;background:#ffffff;border-radius:8px;border:1px solid #e5e7eb">
<tr><td style="padding:20px 24px;border-bottom:1px solid #e5e7eb;font-weight:700;font-size:16px;color:#0f766e">Planio</td></tr>
<tr><td style="padding:20px 24px">{body}</td></tr>
<tr><td style="padding:16px 24px;border-top:1px solid #e5e7eb;{FOOTER_STYLE}">{reason}<br>
<a href="{unsub}" style="color:#6b7280">Unsubscribe from these emails</a> · <a href="{all}" style="color:#6b7280">Turn off all notification emails</a> · <a href="{base}/settings/notifications" style="color:#6b7280">Notification settings</a></td></tr>
</table></td></tr></table></body></html>"#,
        title = esc(title),
        unsub = esc(&links.unsubscribe),
        all = esc(&links.unsubscribe_all),
        base = esc(&links.base_url),
    )
}

fn text_footer(links: &Links, reason: &str) -> String {
    format!(
        "\n--\n{reason}\nUnsubscribe from these emails: {}\nTurn off all notification emails: {}\nNotification settings: {}/settings/notifications\n",
        links.unsubscribe, links.unsubscribe_all, links.base_url
    )
}

fn context_line(item: &Item) -> String {
    match &item.project_name {
        Some(p) if !p.is_empty() => format!("{} · {}", item.workspace_name, p),
        _ => item.workspace_name.clone(),
    }
}

/// The email for one notification.
pub fn render_instant(item: &Item, links: &Links) -> Rendered {
    let n = &item.notification;
    let (head, subject, detail) = describe(item);
    let url = format!("{}{}", links.base_url, item_path(n));
    let reason = format!(
        "You get this email because {} notifications are on for {}.",
        kind_label(&n.kind).to_lowercase(),
        item.recipient_email
    );
    let target = item.task_name.clone().unwrap_or_default();
    let mut text = format!("{head}\n");
    if !target.is_empty() {
        text.push_str(&format!("{target}\n"));
    }
    text.push_str(&format!("{}\n", context_line(item)));
    if let Some(d) = &detail {
        text.push_str(&format!("\n{d}\n"));
    }
    text.push_str(&format!("\nOpen in Planio: {url}\n"));
    text.push_str(&text_footer(links, &reason));
    let body = format!(
        r#"<p style="margin:0 0 6px;font-size:15px;font-weight:600">{head}</p>
{task}<p style="margin:0 0 12px;color:#6b7280;font-size:13px">{ctx}</p>
{detail}<p style="margin:16px 0 0"><a href="{url}" style="display:inline-block;background:#0f766e;color:#ffffff;text-decoration:none;padding:8px 16px;border-radius:6px;font-size:14px">Open in Planio</a></p>"#,
        head = esc(&head),
        task = if target.is_empty() {
            String::new()
        } else {
            format!(
                r#"<p style="margin:0 0 4px;font-size:15px">{}</p>"#,
                esc(&target)
            )
        },
        ctx = esc(&context_line(item)),
        detail = detail
            .map(|d| format!(
                r#"<p style="margin:0;padding:8px 12px;background:#f9fafb;border-left:3px solid #d1d5db;font-size:14px">{}</p>"#,
                esc(&d)
            ))
            .unwrap_or_default(),
        url = esc(&url),
    );
    Rendered {
        html: html_page(&subject, &body, links, &esc(&reason)),
        subject,
        text,
    }
}

/// A digest of several notifications.
pub fn render_digest(items: &[Item], frequency: EmailFrequency, links: &Links) -> Rendered {
    let period = match frequency {
        EmailFrequency::Daily => "daily",
        _ => "hourly",
    };
    let count = items.len();
    let subject = format!(
        "{count} new notification{} in Planio",
        if count == 1 { "" } else { "s" }
    );
    let email = items
        .first()
        .map(|i| i.recipient_email.clone())
        .unwrap_or_default();
    let reason = format!("You get this {period} digest at {email}.");
    let mut text = format!("{subject}\n");
    let mut rows = String::new();
    let mut last_ws = String::new();
    for item in items {
        let (head, _, detail) = describe(item);
        let url = format!("{}{}", links.base_url, item_path(&item.notification));
        let target = item.task_name.clone().unwrap_or_default();
        if item.workspace_name != last_ws {
            last_ws = item.workspace_name.clone();
            text.push_str(&format!("\n{last_ws}\n"));
            rows.push_str(&format!(
                r#"<p style="margin:16px 0 4px;font-size:12px;font-weight:700;color:#6b7280;text-transform:uppercase">{}</p>"#,
                esc(&last_ws)
            ));
        }
        text.push_str(&format!(
            "- {head}{}\n  {url}\n",
            if target.is_empty() {
                String::new()
            } else {
                format!(": {target}")
            }
        ));
        if let Some(d) = &detail {
            text.push_str(&format!("  {d}\n"));
        }
        rows.push_str(&format!(
            r#"<div style="padding:10px 0;border-bottom:1px solid #f0f0f0"><a href="{url}" style="color:#1f2937;text-decoration:none"><span style="font-weight:600">{head}</span>{target}</a>{detail}</div>"#,
            url = esc(&url),
            head = esc(&head),
            target = if target.is_empty() {
                String::new()
            } else {
                format!(" · {}", esc(&target))
            },
            detail = detail
                .map(|d| format!(
                    r#"<div style="color:#6b7280;font-size:13px;margin-top:2px">{}</div>"#,
                    esc(&d)
                ))
                .unwrap_or_default(),
        ));
    }
    text.push_str(&format!("\nOpen your Inbox: {}/inbox\n", links.base_url));
    text.push_str(&text_footer(links, &reason));
    let body = format!(
        r#"<p style="margin:0 0 8px;font-size:15px;font-weight:600">{}</p>{rows}<p style="margin:16px 0 0"><a href="{}/inbox" style="color:#0f766e">Open your Inbox</a></p>"#,
        esc(&subject),
        esc(&links.base_url)
    );
    Rendered {
        html: html_page(&subject, &body, links, &esc(&reason)),
        subject,
        text,
    }
}

// ------------------------------------------------------------------ unsubscribe

/// Unsubscribe scope: every email, or one category (`planio_notify_category`).
pub const SCOPE_ALL: &str = "all";

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// A token for `/api/notify/unsubscribe?t=…` (no expiry; it only turns emails off).
pub fn unsubscribe_token(secret: &[u8], teammate_id: &str, scope: &str) -> String {
    let payload = format!("{teammate_id}:{scope}");
    let mac = hmac_sha256(secret, format!("unsubscribe:{payload}").as_bytes());
    format!("{}.{}", hex::encode(payload), hex::encode(&mac[..16]))
}

/// `(teammate id, scope)` of a valid token.
pub fn verify_unsubscribe_token(secret: &[u8], token: &str) -> Option<(String, String)> {
    let (payload, mac) = token.split_once('.')?;
    let payload = String::from_utf8(hex::decode(payload).ok()?).ok()?;
    let mac = hex::decode(mac).ok()?;
    let expected = hmac_sha256(secret, format!("unsubscribe:{payload}").as_bytes());
    if mac.len() != 16
        || mac
            .iter()
            .zip(&expected[..16])
            .fold(0u8, |a, (x, y)| a | (x ^ y))
            != 0
    {
        return None;
    }
    let (teammate, scope) = payload.split_once(':')?;
    Some((teammate.to_owned(), scope.to_owned()))
}

/// Apply an unsubscribe: `all` turns notification emails off, a category turns
/// that category's emails off. Returns a description of what changed.
pub async fn unsubscribe(db: &Db, teammate_id: &str, scope: &str) -> Result<String> {
    let mut patch = PreferencesPatch::default();
    let mut n = InboxNotificationsPatch::default();
    let what = match scope {
        SCOPE_ALL => {
            patch.email_frequency = Some(EmailFrequency::Off);
            "all notification emails".to_owned()
        }
        "assigned" => {
            n.assigned = Some(false);
            "assignment emails".into()
        }
        "comments" => {
            n.comments = Some(false);
            "comment emails".into()
        }
        "mentions" => {
            n.mentions = Some(false);
            "mention emails".into()
        }
        "likes" => {
            n.likes = Some(false);
            "like emails".into()
        }
        "dueSoon" => {
            n.due_soon = Some(false);
            "due date emails".into()
        }
        "projectUpdates" => {
            n.project_updates = Some(false);
            "project update emails".into()
        }
        "taskUpdates" => {
            n.task_updates = Some(false);
            "task update emails".into()
        }
        "membership" => {
            n.membership = Some(false);
            "membership emails".into()
        }
        "reminders" => {
            n.reminders = Some(false);
            "reminder emails".into()
        }
        other => return Err(crate::Error::Invalid(format!("unknown scope {other}"))),
    };
    patch.email_notifications = n;
    crate::repo::preferences::update(db, teammate_id, patch).await?;
    Ok(what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231() {
        // RFC 4231 test case 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn tokens_round_trip_and_reject_tampering() {
        let t = unsubscribe_token(b"secret", "0ACabc", "comments");
        assert_eq!(
            verify_unsubscribe_token(b"secret", &t),
            Some(("0ACabc".into(), "comments".into()))
        );
        assert_eq!(verify_unsubscribe_token(b"other", &t), None);
        let forged = format!(
            "{}.{}",
            hex::encode("0ACxyz:all"),
            t.split_once('.').unwrap().1
        );
        assert_eq!(verify_unsubscribe_token(b"secret", &forged), None);
        assert_eq!(verify_unsubscribe_token(b"secret", "garbage"), None);
    }
}
