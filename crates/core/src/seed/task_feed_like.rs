//! Every demo teammate likes task 1's first feed.

use sqlx::PgConnection;

use super::{
    task::A_TASK1,
    teammate::{ALEX, DEMO, SAM},
    util::{Ids, insert},
};
use crate::{Result, models::TaskFeedLike};

/// Insert the demo feed likes.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &Ids) -> Result<()> {
    let task_id = ids.get("task", A_TASK1)?;
    let feed_id = ids.get("task_feed", A_TASK1)?;
    for teammate in [DEMO, ALEX, SAM] {
        insert::<TaskFeedLike>(
            conn,
            vec![
                ("teammate_id", ids.get("teammate", teammate)?.into()),
                ("task_id", (&task_id).into()),
                ("task_feed_id", (&feed_id).into()),
            ],
        )
        .await?;
    }
    Ok(())
}
