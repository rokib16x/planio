//! Parsing import files into [`ImportRow`]s: CSV exports of Trello, Jira,
//! Asana and Monday (column presets, overridable with a [`Mapping`]), a
//! generic CSV (Planio's own export columns) and Trello's JSON board export
//! (see [`super::trello`]).

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{Error, Result, repo::planning::text::parse_csv};

/// Where a file comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Trello,
    TrelloJson,
    Jira,
    Asana,
    Monday,
    Csv,
}

impl Source {
    pub const ALL: [Source; 6] = [
        Source::Trello,
        Source::TrelloJson,
        Source::Jira,
        Source::Asana,
        Source::Monday,
        Source::Csv,
    ];

    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "trello" | "trello_csv" => Source::Trello,
            "trello_json" => Source::TrelloJson,
            "jira" => Source::Jira,
            "asana" => Source::Asana,
            "monday" => Source::Monday,
            "csv" | "planio" => Source::Csv,
            other => return Err(Error::Invalid(format!("unknown import source {other:?}"))),
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Source::Trello => "trello",
            Source::TrelloJson => "trello_json",
            Source::Jira => "jira",
            Source::Asana => "asana",
            Source::Monday => "monday",
            Source::Csv => "csv",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Source::Trello => "Trello (CSV)",
            Source::TrelloJson => "Trello (JSON board export)",
            Source::Jira => "Jira (CSV)",
            Source::Asana => "Asana (CSV)",
            Source::Monday => "Monday.com (CSV)",
            Source::Csv => "Planio / generic CSV",
        }
    }
}

/// Which column feeds which task field (header names; `None` = not used).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mapping {
    pub name: Option<String>,
    pub description: Option<String>,
    pub section: Option<String>,
    pub assignee: Option<String>,
    pub due_date: Option<String>,
    pub start_date: Option<String>,
    /// A status / completed column: done words, `true`, or any date.
    pub completed: Option<String>,
    /// Every column with this header; values split on `,` / `;`.
    pub tags: Option<String>,
    /// The parent's external id (or name) for subtasks.
    pub parent: Option<String>,
    /// A stable id per row (re-runs skip rows imported before).
    pub external_id: Option<String>,
    /// Every column with this header becomes a comment.
    pub comments: Option<String>,
}

/// The mapping targets, in UI order: `(field, label)`.
pub const TARGETS: &[(&str, &str)] = &[
    ("name", "Task name"),
    ("description", "Description"),
    ("section", "Section"),
    ("assignee", "Assignee (email or name)"),
    ("dueDate", "Due date"),
    ("startDate", "Start date"),
    ("completed", "Completed / status"),
    ("tags", "Tags"),
    ("parent", "Parent (subtasks)"),
    ("externalId", "Unique id"),
    ("comments", "Comments"),
];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportComment {
    pub author: String,
    pub text: String,
    pub at: Option<DateTime<Utc>>,
}

/// One task to import, source-independent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRow {
    /// Stable per source (the source's id, or a hash of the row).
    pub external_key: String,
    pub name: String,
    pub description: String,
    pub section: String,
    pub assignee: String,
    pub due: Option<DateTime<Utc>>,
    pub start: Option<DateTime<Utc>>,
    pub completed: bool,
    pub tags: Vec<String>,
    /// External key or name of the parent row (subtasks).
    pub parent: String,
    /// Checklist items: `(name, completed)`.
    pub subtasks: Vec<(String, bool)>,
    pub comments: Vec<ImportComment>,
    /// 1-based line / card number, for messages.
    pub line: usize,
}

/// A parsed file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Parsed {
    pub headers: Vec<String>,
    pub mapping: Mapping,
    pub rows: Vec<ImportRow>,
    pub warnings: Vec<String>,
}

/// Header candidates per field and source (first present wins).
fn preset(source: Source) -> [(&'static str, &'static [&'static str]); 11] {
    match source {
        Source::Trello | Source::TrelloJson => [
            ("name", &["card name", "name", "title"]),
            ("description", &["card description", "description"]),
            ("section", &["list name", "list"]),
            ("assignee", &["members", "member", "assignee"]),
            ("dueDate", &["due date", "due"]),
            ("startDate", &["start date", "start"]),
            ("completed", &["due complete", "completed", "archived"]),
            ("tags", &["labels", "label"]),
            ("parent", &["parent card id", "parent"]),
            ("externalId", &["card id", "id"]),
            ("comments", &["comments", "comment"]),
        ],
        Source::Jira => [
            ("name", &["summary"]),
            ("description", &["description"]),
            ("section", &["status"]),
            ("assignee", &["assignee"]),
            ("dueDate", &["due date", "due"]),
            ("startDate", &["start date", "start"]),
            ("completed", &["status category", "status"]),
            ("tags", &["labels"]),
            ("parent", &["parent id", "parent"]),
            ("externalId", &["issue id", "issue key"]),
            ("comments", &["comment"]),
        ],
        Source::Asana => [
            ("name", &["name"]),
            ("description", &["notes"]),
            ("section", &["section/column", "section"]),
            ("assignee", &["assignee email", "assignee"]),
            ("dueDate", &["due date"]),
            ("startDate", &["start date"]),
            ("completed", &["completed at"]),
            ("tags", &["tags"]),
            ("parent", &["parent task"]),
            ("externalId", &["task id"]),
            ("comments", &["comments"]),
        ],
        Source::Monday => [
            ("name", &["name", "item", "item name"]),
            ("description", &["notes", "text", "description"]),
            ("section", &["group"]),
            ("assignee", &["person", "owner", "people", "assignee"]),
            (
                "dueDate",
                &["due date", "date", "timeline - end", "deadline"],
            ),
            ("startDate", &["timeline - start", "start date"]),
            ("completed", &["status"]),
            ("tags", &["tags", "labels"]),
            ("parent", &["parent item id", "subitem of", "parent item"]),
            ("externalId", &["item id", "id"]),
            ("comments", &["updates", "comments"]),
        ],
        Source::Csv => [
            ("name", &["name", "task name", "task", "title"]),
            ("description", &["description", "notes"]),
            ("section", &["section", "section/column", "column"]),
            ("assignee", &["assignee email", "assignee"]),
            ("dueDate", &["due date", "due", "due_date"]),
            ("startDate", &["start date", "start", "start_date"]),
            ("completed", &["completed", "done", "status"]),
            ("tags", &["tags"]),
            ("parent", &["parent task", "parent"]),
            ("externalId", &["id", "task id"]),
            ("comments", &["comments"]),
        ],
    }
}

/// The preset mapping of a source for these headers.
pub fn suggest_mapping(source: Source, headers: &[String]) -> Mapping {
    let lower: Vec<String> = headers.iter().map(|h| h.trim().to_lowercase()).collect();
    let mut m = Mapping::default();
    for (field, names) in preset(source) {
        let found = names
            .iter()
            .find_map(|n| lower.iter().position(|h| h == n))
            .map(|i| headers[i].trim().to_owned());
        let slot = match field {
            "name" => &mut m.name,
            "description" => &mut m.description,
            "section" => &mut m.section,
            "assignee" => &mut m.assignee,
            "dueDate" => &mut m.due_date,
            "startDate" => &mut m.start_date,
            "completed" => &mut m.completed,
            "tags" => &mut m.tags,
            "parent" => &mut m.parent,
            "externalId" => &mut m.external_id,
            _ => &mut m.comments,
        };
        *slot = found;
    }
    m
}

/// Parse a date in the formats the supported exports use.
pub fn parse_any_date(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.with_timezone(&Utc));
    }
    for f in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%m/%d/%Y %H:%M",
        "%m/%d/%Y %I:%M %p",
        "%d/%b/%y %I:%M %p",
        "%d/%b/%Y %I:%M %p",
        "%d/%b/%y %H:%M",
    ] {
        if let Ok(d) = NaiveDateTime::parse_from_str(s, f) {
            return Some(d.and_utc());
        }
    }
    for f in [
        "%Y-%m-%d",
        "%m/%d/%Y",
        "%d.%m.%Y",
        "%d/%b/%y",
        "%d/%b/%Y",
        "%b %d, %Y",
        "%Y/%m/%d",
    ] {
        if let Ok(d) = NaiveDate::parse_from_str(s, f) {
            return d.and_hms_opt(0, 0, 0).map(|t| t.and_utc());
        }
    }
    None
}

/// Whether a status / completed cell means "done".
pub fn is_done(s: &str) -> bool {
    let v = s.trim().to_lowercase();
    if v.is_empty() {
        return false;
    }
    matches!(
        v.as_str(),
        "true"
            | "yes"
            | "y"
            | "1"
            | "x"
            | "done"
            | "closed"
            | "resolved"
            | "complete"
            | "completed"
            | "finished"
            | "fixed"
            | "archived"
    ) || parse_any_date(&v).is_some()
}

/// Trello labels look like `Bug (red), Urgent (orange)`; Jira repeats the
/// column. Split, strip colors, drop empties.
pub fn split_tags(values: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in values {
        for part in v.split([',', ';']) {
            let mut t = part.trim().to_owned();
            if t.ends_with(')')
                && let Some(i) = t.rfind(" (")
            {
                t.truncate(i);
            }
            let t = t.trim().to_owned();
            if !t.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&t)) {
                out.push(t);
            }
        }
    }
    out
}

/// A Jira comment cell (`date;author;text`), else the whole cell.
fn parse_comment(cell: &str) -> ImportComment {
    let parts: Vec<&str> = cell.splitn(3, ';').collect();
    if parts.len() == 3
        && let Some(at) = parse_any_date(parts[0])
    {
        return ImportComment {
            author: parts[1].trim().to_owned(),
            text: parts[2].trim().to_owned(),
            at: Some(at),
        };
    }
    ImportComment {
        author: String::new(),
        text: cell.trim().to_owned(),
        at: None,
    }
}

/// The first of several people (`Ann, Bob` → `Ann`).
fn first_person(s: &str) -> String {
    s.split([',', ';'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// Parse a CSV export with a mapping (or the source's preset).
pub fn parse_csv_rows(source: Source, content: &str, mapping: Option<Mapping>) -> Result<Parsed> {
    let rows = parse_csv(content);
    let Some((header, body)) = rows.split_first() else {
        return Err(Error::Invalid("the file is empty".into()));
    };
    let headers: Vec<String> = header.iter().map(|h| h.trim().to_owned()).collect();
    let mapping = mapping.unwrap_or_else(|| suggest_mapping(source, &headers));
    let col = |name: &Option<String>| -> Vec<usize> {
        match name {
            Some(n) if !n.trim().is_empty() => headers
                .iter()
                .enumerate()
                .filter(|(_, h)| h.eq_ignore_ascii_case(n.trim()))
                .map(|(i, _)| i)
                .collect(),
            _ => vec![],
        }
    };
    let name_c = col(&mapping.name);
    if name_c.is_empty() {
        return Err(Error::Invalid(
            "choose the column that holds the task names".into(),
        ));
    }
    let [
        desc_c,
        sec_c,
        asg_c,
        due_c,
        start_c,
        done_c,
        tag_c,
        par_c,
        ext_c,
        com_c,
    ] = [
        &mapping.description,
        &mapping.section,
        &mapping.assignee,
        &mapping.due_date,
        &mapping.start_date,
        &mapping.completed,
        &mapping.tags,
        &mapping.parent,
        &mapping.external_id,
        &mapping.comments,
    ]
    .map(col);
    let first = |r: &[String], c: &[usize]| -> String {
        c.iter()
            .filter_map(|i| r.get(*i))
            .map(|s| s.trim())
            .find(|s| !s.is_empty())
            .unwrap_or_default()
            .to_owned()
    };
    let all = |r: &[String], c: &[usize]| -> Vec<String> {
        c.iter()
            .filter_map(|i| r.get(*i))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    };
    let mut out = Parsed {
        headers: headers.clone(),
        mapping: mapping.clone(),
        ..Default::default()
    };
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (i, r) in body.iter().enumerate() {
        let line = i + 2;
        let name = first(r, &name_c);
        if name.is_empty() {
            continue;
        }
        let ext = first(r, &ext_c);
        let section = first(r, &sec_c);
        let parent = first(r, &par_c);
        let mut key = if ext.is_empty() {
            format!(
                "row:{}",
                &super::super::sha256_hex(
                    format!("{name}\u{1f}{section}\u{1f}{parent}").as_bytes()
                )[..24]
            )
        } else {
            format!("id:{ext}")
        };
        // Identical rows without ids still get distinct keys.
        let n = seen.entry(key.clone()).or_insert(0);
        *n += 1;
        if *n > 1 {
            if !ext.is_empty() {
                out.warnings
                    .push(format!("line {line}: duplicate id {ext:?}"));
            }
            key = format!("{key}#{n}");
        }
        let due_raw = first(r, &due_c);
        let due = parse_any_date(&due_raw);
        if !due_raw.is_empty() && due.is_none() {
            out.warnings.push(format!(
                "line {line}: could not read the due date {due_raw:?}"
            ));
        }
        out.rows.push(ImportRow {
            external_key: key,
            name: name.chars().take(255).collect(),
            description: first(r, &desc_c),
            section,
            assignee: first_person(&first(r, &asg_c)),
            due,
            start: parse_any_date(&first(r, &start_c)),
            completed: is_done(&first(r, &done_c)),
            tags: split_tags(&all(r, &tag_c)),
            parent,
            subtasks: vec![],
            comments: all(r, &com_c).iter().map(|c| parse_comment(c)).collect(),
            line,
        });
    }
    Ok(out)
}

/// Parse a file of any source.
pub fn parse(source: Source, content: &str, mapping: Option<Mapping>) -> Result<Parsed> {
    match source {
        Source::TrelloJson => super::trello::parse_board(content),
        s => parse_csv_rows(s, content, mapping),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let d = |s| parse_any_date(s).map(|d| d.format("%Y-%m-%d").to_string());
        assert_eq!(d("2024-01-22").as_deref(), Some("2024-01-22"));
        assert_eq!(d("01/22/2024").as_deref(), Some("2024-01-22"));
        assert_eq!(d("22/Jan/24 10:00 AM").as_deref(), Some("2024-01-22"));
        assert_eq!(d("2024-01-22T10:00:00.000Z").as_deref(), Some("2024-01-22"));
        assert_eq!(d("Jan 22, 2024").as_deref(), Some("2024-01-22"));
        assert_eq!(d("soon"), None);
    }

    #[test]
    fn done_words_and_tags() {
        assert!(is_done("Done") && is_done("2024-01-02") && is_done("TRUE"));
        assert!(!is_done("In Progress") && !is_done(""));
        assert_eq!(
            split_tags(&[
                "Bug (red), Urgent (orange)".into(),
                "bug".into(),
                "ux".into()
            ]),
            vec!["Bug", "Urgent", "ux"]
        );
    }

    #[test]
    fn jira_preset() {
        let csv = "Summary,Issue key,Issue id,Status,Assignee,Labels,Labels,Parent id,Comment\n\
                   Login,PRJ-1,100,Done,ann@example.com,auth,web,,\"22/Jan/24 10:00 AM;ann;Looks good\"\n\
                   Fix button,PRJ-2,101,In Progress,Bob,,,100,\n";
        let p = parse(Source::Jira, csv, None).unwrap();
        assert_eq!(p.mapping.external_id.as_deref(), Some("Issue id"));
        assert_eq!(p.rows.len(), 2);
        let r = &p.rows[0];
        assert!(r.completed);
        assert_eq!(r.tags, vec!["auth", "web"]);
        assert_eq!(r.comments[0].text, "Looks good");
        assert_eq!(r.external_key, "id:100");
        assert_eq!(p.rows[1].parent, "100");
        assert!(!p.rows[1].completed);
    }

    #[test]
    fn custom_mapping_and_keys() {
        let csv = "Title,Bucket\nA,One\nA,One\n";
        let m = Mapping {
            name: Some("Title".into()),
            section: Some("Bucket".into()),
            ..Default::default()
        };
        let p = parse(Source::Csv, csv, Some(m)).unwrap();
        assert_eq!(p.rows.len(), 2);
        assert_ne!(p.rows[0].external_key, p.rows[1].external_key);
        assert_eq!(p.rows[0].section, "One");
        assert!(parse(Source::Csv, "Bucket\nx\n", Some(Mapping::default())).is_err());
    }
}
