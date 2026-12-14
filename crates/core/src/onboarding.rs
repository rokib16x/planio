//! Provisioning for newly signed-up teammates: a personal workspace plus the
//! per-teammate defaults the UI expects (My Tasks sections, columns, list and
//! tab statuses), the same rows the seed creates for the demo teammates.

use sqlx::PgConnection;

use crate::{
    Result,
    db::Db,
    id::Prefixed,
    models,
    seed::{
        self, favorite_workspace, teammate_task_column, teammate_task_list_status,
        teammate_task_section, teammate_task_tab_status,
    },
};

/// Create a teammate's personal workspace and defaults. Returns the workspace id.
///
/// Seeds the lookup tables first if they are empty, so sign-up works on a
/// fresh database without the demo data.
pub async fn provision_teammate(db: &Db, teammate_id: &str, name: &str) -> Result<String> {
    let mut tx = db.begin().await?;
    seed::lookups_in(&mut tx).await?;
    let workspace_id = models::Workspace::new_id();
    sqlx::query(
        r#"INSERT INTO workspaces (id, created_by, name, description)
           VALUES ($1, $2, $3, $4)"#,
    )
    .bind(&workspace_id)
    .bind(teammate_id)
    .bind(format!("{name}'s Workspace"))
    .bind(
        serde_json::from_str::<serde_json::Value>(seed::workspace::DESCRIPTION).unwrap_or_default(),
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"INSERT INTO workspace_teammates (id, workspace_id, teammate_id, role, is_owner)
           VALUES ($1, $2, $3, 'Owner', true)"#,
    )
    .bind(models::WorkspaceTeammate::new_id())
    .bind(&workspace_id)
    .bind(teammate_id)
    .execute(&mut *tx)
    .await?;
    create_teammate_defaults(&mut tx, teammate_id, &workspace_id).await?;
    // The workspace owner starts with the workspace as a favorite.
    favorite_workspace::create_for(&mut tx, teammate_id, &workspace_id).await?;
    tx.commit().await?;
    Ok(workspace_id)
}

/// Add an existing teammate to an existing workspace (e.g. after an invite):
/// the membership plus the same per-teammate defaults as sign-up. Does nothing
/// if the teammate is already a member.
pub async fn join_workspace(db: &Db, teammate_id: &str, workspace_id: &str) -> Result<()> {
    let mut tx = db.begin().await?;
    seed::lookups_in(&mut tx).await?;
    // Lock the workspace row so concurrent joins of the same teammate serialize.
    sqlx::query("SELECT 1 FROM workspaces WHERE id = $1 FOR UPDATE")
        .bind(workspace_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| crate::Error::NotFound(format!("workspace {workspace_id}")))?;
    let member: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM workspace_teammates WHERE workspace_id = $1 AND teammate_id = $2)",
    )
    .bind(workspace_id)
    .bind(teammate_id)
    .fetch_one(&mut *tx)
    .await?;
    if member {
        return Ok(());
    }
    sqlx::query(
        r#"INSERT INTO workspace_teammates (id, workspace_id, teammate_id, role, is_owner)
           VALUES ($1, $2, $3, '', false)"#,
    )
    .bind(models::WorkspaceTeammate::new_id())
    .bind(workspace_id)
    .bind(teammate_id)
    .execute(&mut *tx)
    .await?;
    create_teammate_defaults(&mut tx, teammate_id, workspace_id).await?;
    tx.commit().await?;
    Ok(())
}

/// The per-teammate, per-workspace rows the My Tasks UI needs: tab status
/// (List), the four default columns, list status (Incomplete / no sort) and
/// the "Recently assigned" + "Today" sections.
async fn create_teammate_defaults(
    conn: &mut PgConnection,
    teammate_id: &str,
    workspace_id: &str,
) -> Result<()> {
    teammate_task_section::create_for(conn, teammate_id, workspace_id).await?;
    teammate_task_tab_status::create_for(conn, teammate_id, workspace_id).await?;
    teammate_task_column::create_for(conn, teammate_id, workspace_id).await?;
    teammate_task_list_status::create_for(conn, teammate_id, workspace_id).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    //! These tests need a Postgres server: set `PLANIO_TEST_DATABASE_URL` to a
    //! URL whose user may create databases (e.g.
    //! `postgres://planio:planio@localhost:5433/postgres`). Each test creates
    //! and drops its own database. Without the variable they are skipped.

    use super::*;

    struct TempDb {
        admin: String,
        name: String,
        db: Db,
    }

    impl TempDb {
        async fn new() -> Option<Self> {
            let admin = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
            let name = format!(
                "planio_test_{}",
                ulid::Ulid::new().to_string().to_lowercase()
            );
            let pool = sqlx::PgPool::connect(&admin).await.expect("connect admin");
            sqlx::query(sqlx::AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
                .execute(&pool)
                .await
                .expect("create database");
            pool.close().await;
            let (base, _) = admin.rsplit_once('/').expect("database url");
            let db = crate::db::connect(&format!("{base}/{name}"))
                .await
                .expect("connect");
            Some(Self { admin, name, db })
        }

        async fn drop(self) {
            self.db.close().await;
            let pool = sqlx::PgPool::connect(&self.admin)
                .await
                .expect("connect admin");
            let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
                r#"DROP DATABASE IF EXISTS "{}""#,
                self.name
            )))
            .execute(&pool)
            .await;
        }
    }

    async fn count(db: &Db, sql: &str, bind: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .bind(bind)
            .fetch_one(db)
            .await
            .unwrap()
    }

    async fn new_teammate(db: &Db, email: &str) -> String {
        let id = models::Teammate::new_id();
        sqlx::query("INSERT INTO teammates (id, name, email, image) VALUES ($1, 'Test', $2, '')")
            .bind(&id)
            .bind(email)
            .execute(db)
            .await
            .unwrap();
        id
    }

    async fn assert_defaults(db: &Db, teammate_id: &str, workspace_id: &str) {
        let per_ws = |table: &str| {
            format!(
                "SELECT count(*) FROM {table} WHERE teammate_id = $1 AND workspace_id = '{workspace_id}'"
            )
        };
        assert_eq!(
            count(db, &per_ws("teammate_task_tab_status"), teammate_id).await,
            1
        );
        assert_eq!(
            count(db, &per_ws("teammate_task_columns"), teammate_id).await,
            4
        );
        assert_eq!(
            count(db, &per_ws("teammate_task_list_status"), teammate_id).await,
            1
        );
        assert_eq!(
            count(db, &per_ws("teammate_task_sections"), teammate_id).await,
            2
        );
        assert_eq!(
            count(db, &per_ws("workspace_teammates"), teammate_id).await,
            1
        );
        let assigned = count(
            db,
            &format!(
                "SELECT count(*) FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = '{workspace_id}' \
                 AND assigned AND name = 'Recently assigned'"
            ),
            teammate_id,
        )
        .await;
        assert_eq!(assigned, 1);
    }

    #[tokio::test]
    async fn provision_on_fresh_db_seeds_lookups_and_defaults() {
        let Some(t) = TempDb::new().await else { return };
        let teammate_id = new_teammate(&t.db, "new@example.com").await;
        let workspace_id = provision_teammate(&t.db, &teammate_id, "New")
            .await
            .unwrap();
        assert_defaults(&t.db, &teammate_id, &workspace_id).await;
        assert_eq!(
            count(&t.db, "SELECT count(*) FROM colors WHERE $1 <> ''", "x").await,
            100
        );
        assert_eq!(
            count(
                &t.db,
                "SELECT count(*) FROM task_columns WHERE $1 <> ''",
                "x"
            )
            .await,
            8
        );
        assert_eq!(
            count(
                &t.db,
                "SELECT count(*) FROM favorite_workspaces WHERE teammate_id = $1",
                &teammate_id
            )
            .await,
            1
        );

        // A second sign-up reuses the lookup data.
        let other = new_teammate(&t.db, "other@example.com").await;
        provision_teammate(&t.db, &other, "Other").await.unwrap();
        assert_eq!(
            count(&t.db, "SELECT count(*) FROM colors WHERE $1 <> ''", "x").await,
            100
        );

        // Joining someone else's workspace creates the same rows, once.
        join_workspace(&t.db, &other, &workspace_id).await.unwrap();
        join_workspace(&t.db, &other, &workspace_id).await.unwrap();
        assert_defaults(&t.db, &other, &workspace_id).await;
        t.drop().await;
    }

    #[tokio::test]
    async fn seed_is_idempotent_and_demo_user_can_log_in() {
        let Some(t) = TempDb::new().await else { return };
        seed::run(&t.db).await.unwrap();
        let tasks = count(&t.db, "SELECT count(*) FROM tasks WHERE $1 <> ''", "x").await;
        seed::run(&t.db).await.unwrap();
        assert_eq!(
            count(&t.db, "SELECT count(*) FROM tasks WHERE $1 <> ''", "x").await,
            tasks
        );
        assert_eq!(tasks, 32);
        let password = std::env::var("SEED_DEMO_PASSWORD")
            .unwrap_or_else(|_| seed::DEFAULT_DEMO_PASSWORD.to_owned());
        crate::auth::authenticate(&t.db, seed::teammate::DEMO_EMAIL, &password)
            .await
            .unwrap();
        t.drop().await;
    }
}
