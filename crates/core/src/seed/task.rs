//! 32 tasks created by the demo user. The "assigned"
//! ones are assigned to the demo user (My Tasks + App Development); the
//! "no assigned" ones are unassigned (Marketing and loose tasks).

use sqlx::PgConnection;

use super::{
    task_priority::{HIGH, LOW, MEDIUM},
    teammate::DEMO,
    util::{EMPTY_DOC, Ids, add_date, doc, id_by, insert},
};
use crate::{
    Result,
    models::{Task, TaskPriority},
};

// taskAssignedFeed
pub const A_TASK1: &str = "Implement new card design";
pub const A_TASK2: &str = "User bug report";
pub const A_TASK2_SUB1: &str = "User getting sent duplicate notifications";
pub const A_TASK2_SUB2: &str = "User can't invite teammate via modal page";
pub const A_TASK2_SUB3: &str = "Broken links on my page";
pub const A_TASK3: &str = "Design iOS prototype";
pub const A_TASK4: &str = "Scope performance improvements";
pub const A_TASK5: &str = "Implement mobile menu";
pub const A_TASK6: &str = "Support for offline mode";
pub const A_TASK7: &str = "Introduce CI";
pub const A_TASK8: &str = "Login with Google";
pub const A_TASK9: &str = "Implement undo function";
pub const A_TASK10: &str = "Export to PDF file";

// taskNoAssignedFeed
pub const N_TASK1: &str = "Launch updated task list";
pub const N_TASK2: &str = "Finalize workspace design";
pub const N_TASK2_SUB1: &str = "Prep for review";
pub const N_TASK2_SUB2: &str = "Tweak project card design";
pub const N_TASK2_SUB3: &str = "Usability testing for top bar";
// Marketing - Planning
pub const M_TASK1: &str = "Weekly Analytics report";
pub const M_TASK2: &str = "Finalize campaign brief";
pub const M_TASK3: &str = "Kickoff new project";
pub const M_TASK4: &str = "Brainstorming";
// Marketing - Upcoming
pub const M_TASK5: &str = "Brief for Black Friday campaign";
pub const M_TASK6: &str = "Q4 brand campaign";
pub const M_TASK7: &str = "Past campaign performance reports";
pub const M_TASK8: &str = "YouTube promotion";
// Marketing - Content Development
pub const M_TASK9: &str = "Create new assets design";
pub const M_TASK10: &str = "Develop promotion message framework";
pub const M_TASK11: &str = "Draft content for social media promotion";
// Marketing - Campaign Promotion
pub const M_TASK12: &str = "Create sales outreach plan";
pub const M_TASK13: &str = "Finalize press release";
pub const M_TASK14: &str = "Interview Ticktocker";

const TASK1_DESCRIPTION: &str = r#"{"type":"doc","content":[{"type":"paragraph","content":[{"text":"Implement a new card design for the Home page by the end of this month.","type":"text","attrs":{"mentionId":"","mentionType":""}}]},{"type":"paragraph","content":null},{"type":"paragraph","content":[{"text":"Please look at the attachment below.","type":"text","attrs":{"mentionId":"","mentionType":""}}]},{"type":"paragraph","content":null}]}"#;

/// One demo task row.
struct Row {
    name: &'static str,
    /// Days from now.
    due: Option<i64>,
    assigned: bool,
    parent: Option<&'static str>,
    priority: Option<&'static str>,
    /// Days from now; set means completed.
    completed: Option<i64>,
    description: &'static str,
}

const fn row(name: &'static str) -> Row {
    Row {
        name,
        due: None,
        assigned: false,
        parent: None,
        priority: None,
        completed: None,
        description: EMPTY_DOC,
    }
}

const fn assigned(name: &'static str, due: Option<i64>, priority: &'static str) -> Row {
    Row {
        due,
        assigned: true,
        priority: Some(priority),
        ..row(name)
    }
}

const fn unassigned(name: &'static str, due: Option<i64>, priority: Option<&'static str>) -> Row {
    Row {
        due,
        priority,
        ..row(name)
    }
}

/// Insert the demo tasks: the two parent tasks first,
/// then the bulk list.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let parents = [
        assigned(A_TASK2, None, HIGH),
        unassigned(N_TASK2, Some(5), Some(HIGH)),
    ];
    let rows = [
        Row {
            description: TASK1_DESCRIPTION,
            ..assigned(A_TASK1, Some(10), MEDIUM)
        },
        Row {
            parent: Some(A_TASK2),
            ..assigned(A_TASK2_SUB1, Some(5), MEDIUM)
        },
        Row {
            parent: Some(A_TASK2),
            ..assigned(A_TASK2_SUB2, Some(2), MEDIUM)
        },
        Row {
            parent: Some(A_TASK2),
            ..assigned(A_TASK2_SUB3, Some(2), MEDIUM)
        },
        assigned(A_TASK3, Some(2), MEDIUM),
        assigned(A_TASK4, None, MEDIUM),
        assigned(A_TASK5, None, LOW),
        assigned(A_TASK6, None, LOW),
        assigned(A_TASK7, None, LOW),
        Row {
            completed: Some(-2),
            ..assigned(A_TASK8, None, LOW)
        },
        Row {
            completed: Some(-10),
            ..assigned(A_TASK9, None, LOW)
        },
        Row {
            completed: Some(-7),
            ..assigned(A_TASK10, None, LOW)
        },
        // No assigned seed
        unassigned(N_TASK1, Some(2), Some(MEDIUM)),
        Row {
            parent: Some(N_TASK2),
            ..unassigned(N_TASK2_SUB1, Some(2), Some(MEDIUM))
        },
        Row {
            parent: Some(N_TASK2),
            ..unassigned(N_TASK2_SUB2, Some(2), Some(MEDIUM))
        },
        Row {
            parent: Some(N_TASK2),
            ..unassigned(N_TASK2_SUB3, Some(2), Some(MEDIUM))
        },
        // Marketing - Planning
        unassigned(M_TASK1, Some(5), Some(MEDIUM)),
        unassigned(M_TASK2, Some(5), Some(HIGH)),
        unassigned(M_TASK3, Some(2), Some(HIGH)),
        unassigned(M_TASK4, Some(3), None),
        // Marketing - Upcoming
        unassigned(M_TASK5, None, None),
        unassigned(M_TASK6, None, None),
        unassigned(M_TASK7, None, None),
        unassigned(M_TASK8, None, None),
        // Marketing - Content Development
        unassigned(M_TASK9, None, Some(HIGH)),
        unassigned(M_TASK10, None, None),
        unassigned(M_TASK11, None, None),
        // Marketing - Campaign Promotion
        unassigned(M_TASK12, None, Some(HIGH)),
        unassigned(M_TASK13, None, None),
        unassigned(M_TASK14, None, None),
    ];
    let teammate_id = ids.get("teammate", DEMO)?;
    for r in parents.iter().chain(rows.iter()) {
        let priority_id = match r.priority {
            Some(p) => Some(id_by::<TaskPriority>(conn, "name", p).await?),
            None => None,
        };
        let parent_id = match r.parent {
            Some(p) => Some(ids.get("task", p)?),
            None => None,
        };
        let id = insert::<Task>(
            conn,
            vec![
                ("name", r.name.into()),
                ("due_date", r.due.map(add_date).into()),
                (
                    "assignee_id",
                    r.assigned.then(|| teammate_id.clone()).into(),
                ),
                ("created_by", (&teammate_id).into()),
                ("task_parent_id", parent_id.into()),
                ("task_priority_id", priority_id.into()),
                ("completed", r.completed.is_some().into()),
                ("completed_at", r.completed.map(add_date).into()),
                ("description", doc(r.description).into()),
            ],
        )
        .await?;
        ids.set("task", r.name, id);
    }
    Ok(())
}
