//! The `.200` shades offered as project
//! light colors.

use sqlx::PgConnection;

use super::util::{id_by, insert, is_empty};
use crate::{
    Result,
    models::{Color, ProjectLightColor},
};

/// Colors in insertion order.
pub const COLORS: &[&str] = &[
    "gray.200",
    "red.200",
    "orange.200",
    "yellow.200",
    "green.200",
    "teal.200",
    "blue.200",
    "cyan.200",
    "purple.200",
    "pink.200",
];

/// Insert the light colors if `project_light_colors` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<ProjectLightColor>(conn).await? {
        return Ok(());
    }
    for color in COLORS {
        let color_id = id_by::<Color>(conn, "color", color).await?;
        insert::<ProjectLightColor>(conn, vec![("color_id", color_id.into())]).await?;
    }
    Ok(())
}
