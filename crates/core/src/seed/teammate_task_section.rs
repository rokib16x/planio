//! Every teammate's default My Tasks
//! sections. "Recently assigned" (`assigned = true`) is where newly assigned
//! tasks land (see `repo::tasks::task::assign_task`).

use sqlx::PgConnection;

use super::{
    teammate::{ALEX, DEMO, SAM},
    util::{Ids, insert},
    workspace::MY_WORKSPACE,
};
use crate::{Result, models::TeammateTaskSection};

pub const RECENTLY_ASSIGNED: &str = "Recently assigned";
pub const TODAY: &str = "Today";

/// `(name, assigned)` created for each teammate in each workspace.
pub const DEFAULTS: &[(&str, bool)] = &[(RECENTLY_ASSIGNED, true), (TODAY, false)];

/// Create the default sections for one teammate in one workspace; returns
/// their ids in [`DEFAULTS`] order.
pub(crate) async fn create_for(
    conn: &mut PgConnection,
    teammate_id: &str,
    workspace_id: &str,
) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(DEFAULTS.len());
    for (name, assigned) in DEFAULTS {
        out.push(
            insert::<TeammateTaskSection>(
                conn,
                vec![
                    ("workspace_id", workspace_id.into()),
                    ("teammate_id", teammate_id.into()),
                    ("name", (*name).into()),
                    ("assigned", (*assigned).into()),
                ],
            )
            .await?,
        );
    }
    Ok(out)
}

/// Insert the sections of all demo teammates in "My Workspace".
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids) -> Result<()> {
    let workspace_id = ids.get("workspace", MY_WORKSPACE)?;
    for teammate in [DEMO, ALEX, SAM] {
        let teammate_id = ids.get("teammate", teammate)?;
        let sections = create_for(conn, &teammate_id, &workspace_id).await?;
        for ((name, _), id) in DEFAULTS.iter().zip(sections) {
            ids.set("teammate_task_section", format!("{teammate}/{name}"), id);
        }
    }
    Ok(())
}
