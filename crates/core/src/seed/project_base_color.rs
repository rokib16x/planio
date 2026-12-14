//! The `.400` shades offered as project
//! base colors.

use sqlx::PgConnection;

use super::util::{id_by, insert, is_empty};
use crate::{
    Result,
    models::{Color, ProjectBaseColor},
};

/// Colors in insertion order.
pub const COLORS: &[&str] = &[
    "gray.400",
    "red.400",
    "orange.400",
    "yellow.400",
    "green.400",
    "teal.400",
    "blue.400",
    "cyan.400",
    "purple.400",
    "pink.400",
];

/// Insert the base colors if `project_base_colors` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<ProjectBaseColor>(conn).await? {
        return Ok(());
    }
    for color in COLORS {
        let color_id = id_by::<Color>(conn, "color", color).await?;
        insert::<ProjectBaseColor>(conn, vec![("color_id", color_id.into())]).await?;
    }
    Ok(())
}
