//! Two workspaces created by the demo user.
//! Everything else is seeded into the first one ("My Workspace").

use sqlx::PgConnection;

use super::{
    teammate::DEMO,
    util::{Ids, doc, insert},
};
use crate::{Result, models::Workspace};

pub const MY_WORKSPACE: &str = "My Workspace";
pub const MY_WORKSPACE_2: &str = "My Workspace 2";

/// The demo workspace description (also used for the
/// personal workspace created at sign-up).
pub const DESCRIPTION: &str = r#"{
  "type": "doc",
  "content": [
    {
      "type": "paragraph",
      "content": [
        {
          "type": "text",
          "text": "A Workspace is a collection of people that collaborate on projects and tasks. Workspaces can be used by any group of people and do not require a common company email domain."
        }
      ]
    }
  ]
}"#;

/// Insert the demo workspaces.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let created_by = ids.get("teammate", DEMO)?;
    for name in [MY_WORKSPACE, MY_WORKSPACE_2] {
        let id = insert::<Workspace>(
            conn,
            vec![
                ("name", name.into()),
                ("description", doc(DESCRIPTION).into()),
                ("created_by", (&created_by).into()),
            ],
        )
        .await?;
        // The demo shows every feature and skips onboarding.
        crate::repo::workspace::features::mark_all_onboarded(conn, &id).await?;
        ids.set("workspace", name, id);
    }
    Ok(())
}
