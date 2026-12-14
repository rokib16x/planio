//! Every demo task gets its "first" feed entry
//! (the task-created story); task 1 also gets two comments.

use sqlx::PgConnection;

use super::{
    task::*,
    teammate::DEMO,
    util::{EMPTY_DOC, Ids, doc, insert},
};
use crate::{Result, models::TaskFeed};

const LOOK_AT_ATTACHMENT: &str = r#"{"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"Take a look at the attachment above.","attrs":{"mentionId":"","mentionType":""}}]}]}"#;
const REVIEW_PROPOSAL: &str = r#"{"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"Could you give me a review for the proposal?","attrs":{"mentionId":"","mentionType":""}}]}]}"#;

/// Insert the demo feeds. The first feed of each task is recorded in [`Ids`]
/// as `("task_feed", <task name>)`.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let teammate_id = ids.get("teammate", DEMO)?;
    // (task, is_first, description)
    let mut rows = vec![
        (A_TASK1, true, EMPTY_DOC),
        (A_TASK1, false, LOOK_AT_ATTACHMENT),
        (A_TASK1, false, REVIEW_PROPOSAL),
    ];
    let firsts = [
        A_TASK2,
        A_TASK3,
        A_TASK4,
        A_TASK5,
        A_TASK6,
        A_TASK7,
        A_TASK8,
        A_TASK9,
        A_TASK10,
        A_TASK2_SUB1,
        A_TASK2_SUB2,
        A_TASK2_SUB3, // taskNoAssignedFeed
        N_TASK1,
        N_TASK2,
        N_TASK2_SUB1,
        N_TASK2_SUB2,
        N_TASK2_SUB3, // Marketing
        M_TASK1,
        M_TASK2,
        M_TASK3,
        M_TASK4,
        M_TASK5,
        M_TASK6,
        M_TASK7,
        M_TASK8,
        M_TASK9,
        M_TASK10,
        M_TASK11,
        M_TASK12,
        M_TASK13,
        M_TASK14,
    ];
    rows.extend(firsts.into_iter().map(|t| (t, true, EMPTY_DOC)));
    for (task, is_first, description) in rows {
        let id = insert::<TaskFeed>(
            conn,
            vec![
                ("task_id", ids.get("task", task)?.into()),
                ("teammate_id", (&teammate_id).into()),
                ("is_first", is_first.into()),
                ("description", doc(description).into()),
            ],
        )
        .await?;
        if is_first {
            ids.set("task_feed", task, id);
        }
    }
    Ok(())
}
