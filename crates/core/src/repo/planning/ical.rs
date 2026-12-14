//! The secret iCalendar feeds (`GET /ical/<token>.ics`) of a project and of a
//! teammate's My Tasks (see [`super::my_tasks`]): one all-day event per task
//! with a due date (from its start date when it has one), for the feed
//! owner's view.

use chrono::{DateTime, Duration, Utc};

use crate::{Result, db::Db};

/// The calendar for `token` (a project or My Tasks feed), or `None` when the
/// token is unknown or revoked, or its owner may no longer see the project /
/// is no longer in the workspace. `base_url` (e.g.
/// `https://planio.example`) makes task links absolute.
pub async fn feed(
    db: &Db,
    token: &str,
    base_url: &str,
    now: DateTime<Utc>,
) -> Result<Option<String>> {
    if token.is_empty() || token.len() > 128 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let row: Option<(String, String, String, String)> = sqlx::query_as(
        r#"SELECT f.project_id, f.teammate_id, p.name, p.workspace_id
           FROM project_calendar_feeds f JOIN projects p ON p.id = f.project_id
           WHERE f.token = $1"#,
    )
    .bind(token)
    .fetch_optional(db)
    .await?;
    let Some((project_id, teammate_id, project_name, workspace_id)) = row else {
        // Not a project feed: maybe a My Tasks feed.
        return super::my_tasks::feed(db, token, base_url, now).await;
    };
    let member = crate::repo::util::ensure_member(db, &teammate_id, &workspace_id).await;
    if member.is_err() || !super::project_visible(db, &teammate_id, &project_id).await? {
        return Ok(None);
    }
    let tasks: Vec<FeedTask> = sqlx::query_as(
        r#"SELECT t.id, t.name, t.start_date, t.due_date, t.completed, t.updated_at, t.description
           FROM project_tasks pt JOIN tasks t ON t.id = pt.task_id
           WHERE pt.project_id = $1 AND t.due_date IS NOT NULL
           ORDER BY t.due_date, t.id"#,
    )
    .bind(&project_id)
    .fetch_all(db)
    .await?;
    let base = base_url.trim_end_matches('/');
    Ok(Some(calendar(
        "Project calendar",
        &format!("{project_name} (Planio)"),
        &tasks,
        |id| format!("{base}/projects/{project_id}/list/task/{id}"),
        now,
    )))
}

/// A task of a calendar feed (it has a due date).
#[derive(sqlx::FromRow)]
pub(crate) struct FeedTask {
    pub id: String,
    pub name: String,
    pub start_date: Option<DateTime<Utc>>,
    pub due_date: DateTime<Utc>,
    pub completed: bool,
    pub updated_at: DateTime<Utc>,
    pub description: serde_json::Value,
}

/// The VCALENDAR text: one all-day event per task (from its start date when
/// it has one), linking to `url(task_id)`.
pub(crate) fn calendar(
    product: &str,
    name: &str,
    tasks: &[FeedTask],
    url: impl Fn(&str) -> String,
    now: DateTime<Utc>,
) -> String {
    let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_owned(),
        "VERSION:2.0".to_owned(),
        format!("PRODID:-//Planio//{product}//EN"),
        "CALSCALE:GREGORIAN".to_owned(),
        "METHOD:PUBLISH".to_owned(),
        format!("X-WR-CALNAME:{}", escape(name)),
        "X-PUBLISHED-TTL:PT1H".to_owned(),
    ];
    for t in tasks {
        let due = t.due_date.date_naive();
        let start = t
            .start_date
            .map(|s| s.date_naive())
            .filter(|s| *s <= due)
            .unwrap_or(due);
        let url = url(&t.id);
        let text = super::text::doc_text(&t.description);
        let description = if text.is_empty() {
            url.clone()
        } else {
            format!("{text}\n\n{url}")
        };
        lines.extend([
            "BEGIN:VEVENT".to_owned(),
            format!("UID:{}@planio", t.id),
            format!("DTSTAMP:{stamp}"),
            format!("LAST-MODIFIED:{}", t.updated_at.format("%Y%m%dT%H%M%SZ")),
            format!("DTSTART;VALUE=DATE:{}", start.format("%Y%m%d")),
            format!(
                "DTEND;VALUE=DATE:{}",
                (due + Duration::days(1)).format("%Y%m%d")
            ),
            format!(
                "SUMMARY:{}",
                escape(&if t.completed {
                    format!("✓ {}", t.name)
                } else {
                    t.name.clone()
                })
            ),
            format!("DESCRIPTION:{}", escape(&description)),
            format!("URL:{url}"),
            format!(
                "STATUS:{}",
                if t.completed {
                    "CONFIRMED"
                } else {
                    "TENTATIVE"
                }
            ),
            "TRANSP:TRANSPARENT".to_owned(),
            "END:VEVENT".to_owned(),
        ]);
    }
    lines.push("END:VCALENDAR".to_owned());
    let mut out = String::new();
    for l in lines {
        out.push_str(&fold(&l));
    }
    out
}

/// RFC 5545 TEXT escaping.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Fold a content line at 75 octets (without splitting a UTF-8 character)
/// and end it with CRLF.
pub fn fold(line: &str) -> String {
    let mut out = String::new();
    let mut len = 0;
    for c in line.chars() {
        let n = c.len_utf8();
        if len + n > 75 {
            out.push_str("\r\n ");
            len = 1;
        }
        out.push(c);
        len += n;
    }
    out.push_str("\r\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_and_escaping() {
        assert_eq!(escape("a,b;c\\d\ne"), "a\\,b\\;c\\\\d\\ne");
        let long = "SUMMARY:".to_owned() + &"é".repeat(60);
        let folded = fold(&long);
        for l in folded.split("\r\n").filter(|l| !l.is_empty()) {
            assert!(l.len() <= 75, "{l}");
        }
        assert_eq!(folded.replace("\r\n ", ""), long + "\r\n");
    }
}
