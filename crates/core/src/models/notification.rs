//! Wording of notifications, shared by the Inbox (wasm) and the emails (server)
//! so both say the same thing.

use serde_json::Value;

/// The ids in `data[key]` (an array of strings).
pub fn data_ids(data: &Value, key: &str) -> Vec<String> {
    data.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// "Alex", "Alex and Sam", "Alex and 2 others".
pub fn people(names: &[String]) -> String {
    match names {
        [] => "Someone".into(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, rest @ ..] => format!("{a} and {} others", rest.len()),
    }
}

/// One line saying what happened, e.g. "Alex assigned you a task".
///
/// `actors` are the names of the people involved (most recent first); `count`
/// is how many events were coalesced into the entry.
pub fn headline(kind: &str, actors: &[String], count: i32, data: &Value) -> String {
    let who = people(actors);
    let n = count.max(1);
    match kind {
        "assigned" if actors.is_empty() => "A task was assigned to you".into(),
        "assigned" => format!("{who} assigned you a task"),
        "unassigned" => format!("{who} unassigned you from a task"),
        "mentioned" => match data.get("source").and_then(Value::as_str) {
            Some("comment") => format!("{who} mentioned you in a comment"),
            Some("message") => format!("{who} mentioned you in a message"),
            _ => format!("{who} mentioned you in a task"),
        },
        "commented" if n > 1 => format!("{who} left {n} comments"),
        "commented" => format!("{who} commented"),
        "liked" => match data.get("target").and_then(Value::as_str) {
            Some("comment") => format!("{who} liked your comment"),
            _ => format!("{who} liked your task"),
        },
        "completed" => format!("{who} completed a task you follow"),
        "due_date_changed" => format!("{who} changed the due date"),
        "collaborator_added" => format!("{who} added you as a collaborator"),
        "project_added" => format!("{who} added you to a project"),
        "invite_accepted" => format!("{who} accepted your invite"),
        "due_soon" => "Due soon".into(),
        "overdue" => "Overdue".into(),
        "status_update" => format!("{who} posted a status update"),
        "task_added" => {
            let tasks = data_ids(data, "taskIds").len().max(1);
            if tasks == 1 {
                format!("{who} added a task")
            } else {
                format!("{who} added {tasks} tasks")
            }
        }
        "reminder" => "Reminder".into(),
        _ => "New activity".into(),
    }
}

/// A short label of a kind (filters, settings).
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "assigned" => "Assigned",
        "unassigned" => "Unassigned",
        "mentioned" => "Mention",
        "commented" => "Comment",
        "liked" => "Like",
        "completed" => "Completed",
        "due_date_changed" => "Due date",
        "collaborator_added" => "Collaborator",
        "project_added" => "Project",
        "invite_accepted" => "Invite",
        "due_soon" => "Due soon",
        "overdue" => "Overdue",
        "status_update" => "Status update",
        "task_added" => "New tasks",
        "reminder" => "Reminder",
        _ => "Activity",
    }
}

/// `ON_TRACK` → "On track".
pub fn status_label(status: &str) -> String {
    let lower = status.replace('_', " ").to_lowercase();
    let mut c = lower.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wording() {
        let alex = vec!["Alex".to_owned()];
        assert_eq!(
            headline("assigned", &alex, 1, &json!({})),
            "Alex assigned you a task"
        );
        assert_eq!(
            headline("commented", &alex, 3, &json!({})),
            "Alex left 3 comments"
        );
        assert_eq!(
            headline(
                "liked",
                &["A".into(), "B".into(), "C".into()],
                3,
                &json!({"target": "comment"})
            ),
            "A and 2 others liked your comment"
        );
        assert_eq!(
            headline("task_added", &alex, 2, &json!({"taskIds": ["a", "b"]})),
            "Alex added 2 tasks"
        );
        assert_eq!(status_label("AT_RISK"), "At risk");
    }
}
