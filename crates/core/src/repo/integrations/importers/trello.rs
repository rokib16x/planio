//! Trello's JSON board export (Board menu → Print, export and share → Export
//! as JSON): lists become sections, cards tasks, checklist items subtasks,
//! labels tags and `commentCard` actions comments. Archived cards (and cards
//! of archived lists) are imported as completed.

use std::collections::HashMap;

use serde::Deserialize;

use super::sources::{ImportComment, Mapping, Parsed, parse_any_date};
use crate::{Error, Result};

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Board {
    lists: Vec<List>,
    cards: Vec<Card>,
    labels: Vec<Label>,
    checklists: Vec<Checklist>,
    actions: Vec<Action>,
    members: Vec<Member>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct List {
    id: String,
    name: String,
    closed: bool,
    pos: f64,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Card {
    id: String,
    name: String,
    desc: String,
    id_list: String,
    due: Option<String>,
    start: Option<String>,
    due_complete: bool,
    closed: bool,
    id_labels: Vec<String>,
    id_members: Vec<String>,
    pos: f64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Label {
    id: String,
    name: String,
    color: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Checklist {
    id_card: String,
    pos: f64,
    check_items: Vec<CheckItem>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CheckItem {
    name: String,
    state: String,
    pos: f64,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Action {
    #[serde(rename = "type")]
    kind: String,
    date: String,
    data: ActionData,
    member_creator: Option<Member>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ActionData {
    text: String,
    card: Option<CardRef>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CardRef {
    id: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
struct Member {
    id: String,
    full_name: String,
    username: String,
}

/// Parse a board export.
pub fn parse_board(content: &str) -> Result<Parsed> {
    let board: Board = serde_json::from_str(content.trim_start_matches('\u{feff}'))
        .map_err(|e| Error::Invalid(format!("not a Trello board export: {e}")))?;
    if board.cards.is_empty() && board.lists.is_empty() {
        return Err(Error::Invalid("the board has no lists or cards".into()));
    }
    let lists: HashMap<&str, &List> = board.lists.iter().map(|l| (l.id.as_str(), l)).collect();
    let labels: HashMap<&str, &Label> = board.labels.iter().map(|l| (l.id.as_str(), l)).collect();
    let members: HashMap<&str, &Member> =
        board.members.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut cards: Vec<&Card> = board.cards.iter().collect();
    // Cards in list order, then card order.
    cards.sort_by(|a, b| {
        let la = lists
            .get(a.id_list.as_str())
            .map(|l| l.pos)
            .unwrap_or(f64::MAX);
        let lb = lists
            .get(b.id_list.as_str())
            .map(|l| l.pos)
            .unwrap_or(f64::MAX);
        la.total_cmp(&lb).then(a.pos.total_cmp(&b.pos))
    });
    let mut out = Parsed {
        headers: vec![],
        mapping: Mapping::default(),
        rows: vec![],
        warnings: vec![],
    };
    for (i, c) in cards.iter().enumerate() {
        if c.name.trim().is_empty() {
            continue;
        }
        let list = lists.get(c.id_list.as_str());
        let mut checklists: Vec<&Checklist> = board
            .checklists
            .iter()
            .filter(|cl| cl.id_card == c.id)
            .collect();
        checklists.sort_by(|a, b| a.pos.total_cmp(&b.pos));
        let mut subtasks = Vec::new();
        for cl in checklists {
            let mut items: Vec<&CheckItem> = cl.check_items.iter().collect();
            items.sort_by(|a, b| a.pos.total_cmp(&b.pos));
            for it in items {
                if !it.name.trim().is_empty() {
                    subtasks.push((
                        it.name.trim().chars().take(255).collect(),
                        it.state == "complete",
                    ));
                }
            }
        }
        let mut comments: Vec<ImportComment> = board
            .actions
            .iter()
            .filter(|a| {
                a.kind == "commentCard" && a.data.card.as_ref().is_some_and(|r| r.id == c.id)
            })
            .map(|a| ImportComment {
                author: a
                    .member_creator
                    .as_ref()
                    .map(|m| {
                        if m.full_name.is_empty() {
                            m.username.clone()
                        } else {
                            m.full_name.clone()
                        }
                    })
                    .unwrap_or_default(),
                text: a.data.text.clone(),
                at: parse_any_date(&a.date),
            })
            .collect();
        // Trello lists actions newest first.
        comments.sort_by_key(|a| a.at);
        out.rows.push(super::sources::ImportRow {
            external_key: format!("id:{}", c.id),
            name: c.name.trim().chars().take(255).collect(),
            description: c.desc.clone(),
            section: list.map(|l| l.name.clone()).unwrap_or_default(),
            assignee: c
                .id_members
                .first()
                .and_then(|m| members.get(m.as_str()))
                .map(|m| m.full_name.clone())
                .unwrap_or_default(),
            due: c.due.as_deref().and_then(parse_any_date),
            start: c.start.as_deref().and_then(parse_any_date),
            completed: c.due_complete || c.closed || list.is_some_and(|l| l.closed),
            tags: c
                .id_labels
                .iter()
                .filter_map(|l| labels.get(l.as_str()))
                .map(|l| {
                    if l.name.trim().is_empty() {
                        l.color.clone().unwrap_or_default()
                    } else {
                        l.name.trim().to_owned()
                    }
                })
                .filter(|t| !t.is_empty())
                .collect(),
            parent: String::new(),
            subtasks,
            comments,
            line: i + 1,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board() {
        let json = r#"{
          "name": "Launch",
          "lists": [{"id": "l2", "name": "Done", "pos": 2}, {"id": "l1", "name": "To do", "pos": 1}],
          "labels": [{"id": "lb1", "name": "Bug", "color": "red"}, {"id": "lb2", "name": "", "color": "green"}],
          "members": [{"id": "m1", "fullName": "Alex Doe", "username": "alex"}],
          "cards": [
            {"id": "c2", "name": "Ship", "idList": "l2", "pos": 1, "dueComplete": true},
            {"id": "c1", "name": "Write copy", "desc": "Hero text", "idList": "l1", "pos": 1,
             "idLabels": ["lb1", "lb2"], "idMembers": ["m1"], "due": "2026-12-01T12:00:00.000Z"}
          ],
          "checklists": [{"idCard": "c1", "pos": 1, "checkItems": [
            {"name": "Draft", "state": "complete", "pos": 1}, {"name": "Review", "state": "incomplete", "pos": 2}]}],
          "actions": [{"type": "commentCard", "date": "2026-11-01T10:00:00.000Z",
                       "data": {"text": "Nice", "card": {"id": "c1"}}, "memberCreator": {"fullName": "Alex Doe"}}]
        }"#;
        let p = parse_board(json).unwrap();
        assert_eq!(p.rows.len(), 2);
        let c1 = &p.rows[0];
        assert_eq!(c1.name, "Write copy");
        assert_eq!(c1.section, "To do");
        assert_eq!(c1.tags, vec!["Bug", "green"]);
        assert_eq!(c1.assignee, "Alex Doe");
        assert_eq!(
            c1.subtasks,
            vec![("Draft".into(), true), ("Review".into(), false)]
        );
        assert_eq!(c1.comments[0].text, "Nice");
        assert!(c1.due.is_some());
        assert!(p.rows[1].completed);
        assert!(parse_board("[]").is_err());
    }
}
