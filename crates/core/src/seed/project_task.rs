//! Which demo tasks sit in which project section.

use sqlx::PgConnection;

use super::{
    project::{APP_DEVELOPMENT, MARKETING},
    project_task_section::*,
    task::*,
    util::{Ids, insert, order_by_task_creation},
};
use crate::{Result, models::ProjectTask};

/// Insert the demo project tasks.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let rows = [
        // App Development
        (APP_DEVELOPMENT, A_TASK1, BACKLOG),
        (APP_DEVELOPMENT, A_TASK2, BACKLOG),
        (APP_DEVELOPMENT, A_TASK3, BACKLOG),
        (APP_DEVELOPMENT, A_TASK4, READY),
        (APP_DEVELOPMENT, A_TASK5, READY),
        (APP_DEVELOPMENT, A_TASK6, READY),
        (APP_DEVELOPMENT, A_TASK7, IN_PROGRESS),
        (APP_DEVELOPMENT, A_TASK8, IN_PROGRESS),
        (APP_DEVELOPMENT, A_TASK9, IN_PROGRESS),
        (APP_DEVELOPMENT, A_TASK10, IN_PROGRESS),
        (APP_DEVELOPMENT, A_TASK2_SUB1, IN_PROGRESS),
        (APP_DEVELOPMENT, A_TASK2_SUB2, DONE),
        (APP_DEVELOPMENT, A_TASK2_SUB3, DONE),
        // Marketing - Planning
        (MARKETING, M_TASK1, PLANNING),
        (MARKETING, M_TASK2, PLANNING),
        (MARKETING, M_TASK3, PLANNING),
        (MARKETING, M_TASK4, PLANNING),
        // Marketing - Upcoming
        (MARKETING, M_TASK5, UPCOMING),
        (MARKETING, M_TASK6, UPCOMING),
        (MARKETING, M_TASK7, UPCOMING),
        (MARKETING, M_TASK8, UPCOMING),
        // Marketing - Content Development
        (MARKETING, M_TASK9, CONTENT_DEVELOPMENT),
        (MARKETING, M_TASK10, CONTENT_DEVELOPMENT),
        (MARKETING, M_TASK11, CONTENT_DEVELOPMENT),
        // Marketing - Campaign Promotion
        (MARKETING, M_TASK12, CAMPAIGN),
        (MARKETING, M_TASK13, CAMPAIGN),
        (MARKETING, M_TASK14, CAMPAIGN),
    ];
    let mut inserted = Vec::with_capacity(rows.len());
    for (project, task, section) in rows {
        let id = insert::<ProjectTask>(
            conn,
            vec![
                ("project_id", ids.get("project", project)?.into()),
                ("task_id", ids.get("task", task)?.into()),
                (
                    "project_task_section_id",
                    ids.get("project_task_section", &format!("{project}/{section}"))?
                        .into(),
                ),
            ],
        )
        .await?;
        inserted.push(id);
    }
    order_by_task_creation::<ProjectTask>(conn, "project_task_section_id", &inserted).await
}
