//! Seed rows for `task_priorities`.

use sqlx::PgConnection;

use super::util::{id_by, insert, is_empty};
use crate::{
    Result,
    models::{Color, TaskPriority},
};

pub const LOW: &str = "Low";
pub const MEDIUM: &str = "Medium";
pub const HIGH: &str = "High";

/// `(name, priority_type, color)` in insertion order.
pub const PRIORITIES: &[(&str, &str, &str)] = &[
    (LOW, "LOW", "green.400"),
    (MEDIUM, "MEDIUM", "orange.400"),
    (HIGH, "HIGH", "red.400"),
];

/// Insert the priorities if `task_priorities` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<TaskPriority>(conn).await? {
        return Ok(());
    }
    for (name, ty, color) in PRIORITIES {
        let color_id = id_by::<Color>(conn, "color", color).await?;
        insert::<TaskPriority>(
            conn,
            vec![
                ("name", (*name).into()),
                ("priority_type", (*ty).into()),
                ("color_id", color_id.into()),
            ],
        )
        .await?;
    }
    Ok(())
}
