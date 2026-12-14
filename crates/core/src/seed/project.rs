//! Three projects in "My Workspace".

use chrono::Utc;
use sqlx::PgConnection;

use super::{
    teammate::DEMO,
    util::{Ids, doc, id_by, insert},
    workspace::MY_WORKSPACE,
};
use crate::{
    Result,
    models::{Color, Icon, Project, ProjectBaseColor, ProjectIcon, ProjectLightColor},
};

pub const APP_DEVELOPMENT: &str = "App Development";
pub const MARKETING: &str = "Marketing";
pub const CUSTOMER_SUCCESS: &str = "Customer Success";

/// All demo projects in insertion order.
pub const PROJECTS: &[&str] = &[APP_DEVELOPMENT, MARKETING, CUSTOMER_SUCCESS];

fn description(team: &str) -> String {
    format!(
        r#"{{"type":"doc","content":[{{"type":"paragraph","content":[{{"type":"text","text":"Welcome to the {team} team! We’ll be using this project to track our progress on our Q1 product launch. Final ad designs are in the “Key Resources” section below. Use this form to submit new ideas! 😆","attrs":{{"mentionId":"","mentionType":""}}}}]}},{{"type":"paragraph","content":null}},{{"type":"paragraph","content":null}},{{"type":"paragraph","content":null}},{{"type":"paragraph","content":null}}]}}"#
    )
}

/// Insert the demo projects.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let created_by = ids.get("teammate", DEMO)?;
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    // Both dated projects are due now.
    let now = Some(Utc::now());
    // (name, base color, light color, icon, due date)
    let rows = [
        (APP_DEVELOPMENT, "pink.400", "pink.200", "sun", now),
        (MARKETING, "teal.400", "teal.200", "moon", now),
        (CUSTOMER_SUCCESS, "orange.400", "orange.200", "moon", None),
    ];
    for (name, base, light, icon, due_date) in rows {
        let base_color_id = project_base_color(conn, base).await?;
        let light_color_id = project_light_color(conn, light).await?;
        let icon_id = project_icon(conn, icon).await?;
        let id = insert::<Project>(
            conn,
            vec![
                ("name", name.into()),
                ("workspace_id", (&workspace_id).into()),
                ("project_base_color_id", base_color_id.into()),
                ("project_light_color_id", light_color_id.into()),
                ("project_icon_id", icon_id.into()),
                ("description", doc(&description(name)).into()),
                ("description_title", "How we'll collaborate".into()),
                ("due_date", due_date.into()),
                ("created_by", (&created_by).into()),
            ],
        )
        .await?;
        ids.set("project", name, id);
    }
    Ok(())
}

/// The project base color for a color token.
async fn project_base_color(conn: &mut PgConnection, color: &str) -> Result<String> {
    let color_id = id_by::<Color>(conn, "color", color).await?;
    id_by::<ProjectBaseColor>(conn, "color_id", &color_id).await
}

/// The project light color for a color token.
async fn project_light_color(conn: &mut PgConnection, color: &str) -> Result<String> {
    let color_id = id_by::<Color>(conn, "color", color).await?;
    id_by::<ProjectLightColor>(conn, "color_id", &color_id).await
}

/// The project icon for an icon name.
async fn project_icon(conn: &mut PgConnection, icon: &str) -> Result<String> {
    let icon_id = id_by::<Icon>(conn, "icon", icon).await?;
    id_by::<ProjectIcon>(conn, "icon_id", &icon_id).await
}
