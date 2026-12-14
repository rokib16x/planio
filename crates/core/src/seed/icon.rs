//! Icon names (`name` = `icon`) used by projects.

use sqlx::PgConnection;

use super::util::{insert, is_empty};
use crate::{Result, models::Icon};

/// Icon names in insertion order.
pub const ICONS: &[&str] = &[
    "play",
    "home",
    "moon",
    "sun",
    "menu",
    "codeAlt",
    "rocket",
    "idCard",
    "trashAlt",
    "task",
    "bell",
    "notification",
    "barChart",
    "bookOpen",
    "layerPlus",
    "mobile",
    "movie",
    "shapePolygon",
    "spreadsheet",
    "layout",
];

/// Insert the icons if `icons` is empty.
pub(crate) async fn seed(conn: &mut PgConnection) -> Result<()> {
    if !is_empty::<Icon>(conn).await? {
        return Ok(());
    }
    for icon in ICONS {
        insert::<Icon>(
            conn,
            vec![("name", (*icon).into()), ("icon", (*icon).into())],
        )
        .await?;
    }
    Ok(())
}
