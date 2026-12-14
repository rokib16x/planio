//! Four sections per demo project,
//! created a day apart so they sort in board order.

use sqlx::PgConnection;

use super::{
    project::{APP_DEVELOPMENT, CUSTOMER_SUCCESS, MARKETING},
    util::{Ids, V, add_date, insert},
};
use crate::{Result, models::ProjectTaskSection};

// App Development (also used by Customer Success)
pub const BACKLOG: &str = "Backlog";
pub const READY: &str = "Ready";
pub const IN_PROGRESS: &str = "In Progress";
pub const DONE: &str = "Done";
// Marketing
pub const UPCOMING: &str = "Upcoming Work";
pub const PLANNING: &str = "Planning";
pub const CONTENT_DEVELOPMENT: &str = "Content Development";
pub const CAMPAIGN: &str = "Campaign Promotion";

/// Insert the demo project sections.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let rows = [
        (APP_DEVELOPMENT, [BACKLOG, READY, IN_PROGRESS, DONE]),
        (
            MARKETING,
            [UPCOMING, PLANNING, CONTENT_DEVELOPMENT, CAMPAIGN],
        ),
        (CUSTOMER_SUCCESS, [BACKLOG, READY, IN_PROGRESS, DONE]),
    ];
    for (project, sections) in rows {
        let project_id = ids.get("project", project)?;
        // Created 3, 2 and 1 days ago; the last one now.
        for (name, days) in sections
            .into_iter()
            .zip([Some(-3), Some(-2), Some(-1), None])
        {
            let mut cols: Vec<(&'static str, V)> =
                vec![("project_id", (&project_id).into()), ("name", name.into())];
            if let Some(days) = days {
                cols.push(("created_at", add_date(days).into()));
            }
            let id = insert::<ProjectTaskSection>(conn, cols).await?;
            ids.set("project_task_section", format!("{project}/{name}"), id);
        }
    }
    Ok(())
}
