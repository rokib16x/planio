//! The demo user's My Tasks.

use sqlx::PgConnection;

use super::{
    task::*,
    teammate::DEMO,
    teammate_task_section::{RECENTLY_ASSIGNED, TODAY},
    util::{Ids, insert, order_by_task_creation},
    workspace::MY_WORKSPACE,
};
use crate::{Result, models::TeammateTask};

/// Insert the demo user's teammate tasks.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let teammate_id = ids.get("teammate", DEMO)?;
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    let rows = [
        (A_TASK1, RECENTLY_ASSIGNED),
        (A_TASK2, RECENTLY_ASSIGNED),
        (A_TASK3, RECENTLY_ASSIGNED),
        (A_TASK4, RECENTLY_ASSIGNED),
        (A_TASK5, RECENTLY_ASSIGNED),
        (A_TASK6, RECENTLY_ASSIGNED),
        (A_TASK7, RECENTLY_ASSIGNED),
        (A_TASK8, RECENTLY_ASSIGNED),
        (A_TASK9, RECENTLY_ASSIGNED),
        (A_TASK10, TODAY),
        (A_TASK2_SUB1, TODAY),
        (A_TASK2_SUB2, TODAY),
        (A_TASK2_SUB3, TODAY),
    ];
    let mut inserted = Vec::with_capacity(rows.len());
    for (task, section) in rows {
        let id = insert::<TeammateTask>(
            conn,
            vec![
                ("teammate_id", (&teammate_id).into()),
                ("task_id", ids.get("task", task)?.into()),
                (
                    "teammate_task_section_id",
                    ids.get("teammate_task_section", &format!("{DEMO}/{section}"))?
                        .into(),
                ),
                ("workspace_id", (&workspace_id).into()),
            ],
        )
        .await?;
        inserted.push(id);
    }
    order_by_task_creation::<TeammateTask>(conn, "teammate_task_section_id", &inserted).await
}
