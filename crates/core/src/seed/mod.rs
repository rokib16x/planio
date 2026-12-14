//! Seed data: lookup data plus a demo workspace. One module per table; [`run`]
//! calls them in dependency order.
//!
//! - It never truncates. Each lookup table is filled only when empty, and the
//!   demo data only when the demo user (`demo@planio.dev`) does not exist, so
//!   running it twice is a no-op. Everything runs in one transaction under an
//!   advisory lock.
//! - Neutral demo identities and local placeholder assets (`public/seed/`).
//! - Demo teammates get a password hash (`SEED_DEMO_PASSWORD`, default
//!   [`DEFAULT_DEMO_PASSWORD`]) and all of them get the per-teammate My Tasks
//!   rows.

use sqlx::PgConnection;

use crate::{Result, db::Db};

pub mod activity_type;
pub mod archived_task_activity;
pub mod archived_task_activity_task;
pub mod archived_workspace_activity;
pub mod archived_workspace_activity_task;
pub mod color;
pub mod favorite_project;
pub mod favorite_workspace;
pub mod file_type;
pub mod icon;
pub mod project;
pub mod project_base_color;
pub mod project_icon;
pub mod project_light_color;
pub mod project_task;
pub mod project_task_column;
pub mod project_task_list_status;
pub mod project_task_section;
pub mod project_teammate;
pub mod tag;
pub mod task;
pub mod task_activity;
pub mod task_activity_task;
pub mod task_collaborator;
pub mod task_column;
pub mod task_feed;
pub mod task_feed_like;
pub mod task_file;
pub mod task_like;
pub mod task_list_completed_status;
pub mod task_list_sort_status;
pub mod task_priority;
pub mod task_section;
pub mod task_tag;
pub mod teammate;
pub mod teammate_task;
pub mod teammate_task_column;
pub mod teammate_task_list_status;
pub mod teammate_task_section;
pub mod teammate_task_tab_status;
pub(crate) mod util;
pub mod workspace;
pub mod workspace_activity;
pub mod workspace_activity_task;
pub mod workspace_teammate;

/// Password of the demo teammates when `SEED_DEMO_PASSWORD` is not set
/// (local development only).
pub const DEFAULT_DEMO_PASSWORD: &str = "planio-demo-password";

/// Serializes concurrent seeding (seed binary, sign-ups on a fresh database).
const LOCK_KEY: i64 = 0x706c_616e_696f; // "planio"

/// Seed the lookup tables and, unless already present, the demo data.
pub async fn run(db: &Db) -> Result<()> {
    let password =
        std::env::var("SEED_DEMO_PASSWORD").unwrap_or_else(|_| DEFAULT_DEMO_PASSWORD.to_owned());
    let mut tx = db.begin().await?;
    lock(&mut tx).await?;
    // Demo rows are not news: no notifications or task history for them
    // (migrations/0011_notifications.sql).
    sqlx::query("SELECT set_config('planio.seeding', 'on', true)")
        .execute(&mut *tx)
        .await?;
    let conn: &mut PgConnection = &mut tx;
    let demo = !demo_exists(conn).await?;
    let mut ids = util::Ids::default();

    // Dependency order; lookup seeders skip tables
    // that already have rows.
    color::seed(conn).await?;
    icon::seed(conn).await?;
    file_type::seed(conn).await?;
    if demo {
        teammate::seed(conn, &mut ids, &password).await?;
        workspace::seed(conn, &mut ids).await?;
    }
    project_base_color::seed(conn).await?;
    project_light_color::seed(conn).await?;
    project_icon::seed(conn).await?;
    if demo {
        project::seed(conn, &mut ids).await?;
        project_teammate::seed(conn, &ids).await?;
        workspace_teammate::seed(conn, &ids).await?;
    }
    task_column::seed(conn).await?;
    task_list_completed_status::seed(conn).await?;
    task_list_sort_status::seed(conn).await?;
    task_section::seed(conn).await?;
    task_priority::seed(conn).await?;
    if demo {
        tag::seed(conn, &mut ids).await?;

        task::seed(conn, &mut ids).await?;
        teammate_task_section::seed(conn, &mut ids).await?;
        teammate_task::seed(conn, &ids).await?;
        project_task_section::seed(conn, &mut ids).await?;
        project_task::seed(conn, &ids).await?;

        task_like::seed(conn, &ids).await?;
        task_tag::seed(conn, &ids).await?;
        task_collaborator::seed(conn, &ids).await?;
        task_feed::seed(conn, &mut ids).await?;
        task_feed_like::seed(conn, &ids).await?;
        task_file::seed(conn, &ids).await?;

        favorite_project::seed(conn, &ids).await?;
        favorite_workspace::seed(conn, &ids).await?;
        teammate_task_tab_status::seed(conn, &ids).await?;
        teammate_task_column::seed(conn, &ids).await?;
        teammate_task_list_status::seed(conn, &ids).await?;
        project_task_column::seed(conn, &ids).await?;
        project_task_list_status::seed(conn, &ids).await?;
    }
    activity_type::seed(conn).await?;
    if demo {
        task_activity::seed(conn, &mut ids).await?;
        task_activity_task::seed(conn, &ids).await?;
        workspace_activity::seed(conn, &mut ids).await?;
        workspace_activity_task::seed(conn, &ids).await?;

        archived_task_activity::seed(conn, &mut ids).await?;
        archived_task_activity_task::seed(conn, &ids).await?;
        archived_workspace_activity::seed(conn, &mut ids).await?;
        archived_workspace_activity_task::seed(conn, &ids).await?;
        // The Inbox reads `notifications`: turn the demo activity into entries.
        sqlx::query("SELECT planio_notifications_from_activities()")
            .execute(&mut *conn)
            .await?;
    }
    tx.commit().await?;
    if demo {
        tracing::info!(email = teammate::DEMO_EMAIL, "seeded lookup and demo data");
    } else {
        tracing::info!("demo data already present; lookup tables checked");
    }
    Ok(())
}

/// Seed only the lookup tables (colors, icons, task columns, statuses…) that
/// are still empty. Needed before any teammate can be provisioned.
pub async fn lookups(db: &Db) -> Result<()> {
    let mut tx = db.begin().await?;
    lookups_in(&mut tx).await?;
    tx.commit().await?;
    Ok(())
}

/// [`lookups`] inside the caller's transaction.
pub(crate) async fn lookups_in(conn: &mut PgConnection) -> Result<()> {
    if lookups_present(conn).await? {
        return Ok(());
    }
    lock(conn).await?;
    color::seed(conn).await?;
    icon::seed(conn).await?;
    file_type::seed(conn).await?;
    project_base_color::seed(conn).await?;
    project_light_color::seed(conn).await?;
    project_icon::seed(conn).await?;
    task_column::seed(conn).await?;
    task_list_completed_status::seed(conn).await?;
    task_list_sort_status::seed(conn).await?;
    task_section::seed(conn).await?;
    task_priority::seed(conn).await?;
    activity_type::seed(conn).await?;
    Ok(())
}

/// Whether every lookup table has rows (fast path, no lock).
async fn lookups_present(conn: &mut PgConnection) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        r#"SELECT EXISTS (SELECT 1 FROM colors)
             AND EXISTS (SELECT 1 FROM icons)
             AND EXISTS (SELECT 1 FROM file_types)
             AND EXISTS (SELECT 1 FROM project_base_colors)
             AND EXISTS (SELECT 1 FROM project_light_colors)
             AND EXISTS (SELECT 1 FROM project_icons)
             AND EXISTS (SELECT 1 FROM task_columns)
             AND EXISTS (SELECT 1 FROM task_list_completed_status)
             AND EXISTS (SELECT 1 FROM task_list_sort_status)
             AND EXISTS (SELECT 1 FROM task_sections)
             AND EXISTS (SELECT 1 FROM task_priorities)
             AND EXISTS (SELECT 1 FROM activity_types)"#,
    )
    .fetch_one(&mut *conn)
    .await?)
}

/// Take the seed advisory lock until the end of the current transaction.
async fn lock(conn: &mut PgConnection) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(LOCK_KEY)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn demo_exists(conn: &mut PgConnection) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM teammates WHERE lower(email) = $1)",
    )
    .bind(teammate::DEMO_EMAIL)
    .fetch_one(&mut *conn)
    .await?)
}
