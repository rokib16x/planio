//! Database tests for operations: the event bus across two instances, session
//! revocation across instances, shared rate limits, exclusive jobs and the
//! workspace purge. They need Postgres (`PLANIO_TEST_DATABASE_URL`, e.g.
//! `postgres://planio:planio@localhost:5433/`) and create/drop their own
//! `planio_ops_*` database; skipped without it.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use serde_json::json;

use super::{
    jobs::{self, JobOutcome},
    purge,
    rate_limit::{self, Limit},
};
use crate::{
    auth::{self, AuthKeys, Revocations},
    db::Db,
    events::{Event, EventBus},
    id::Prefixed,
    models,
    repo::media::Media,
};

struct TempDb {
    admin: String,
    name: String,
    url: String,
    db: Db,
}

impl TempDb {
    async fn new() -> Option<Self> {
        let admin = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
        let name = format!(
            "planio_ops_{}",
            ulid::Ulid::new().to_string().to_lowercase()
        );
        let pool = sqlx::PgPool::connect(&admin).await.expect("connect admin");
        sqlx::query(sqlx::AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
            .execute(&pool)
            .await
            .expect("create database");
        pool.close().await;
        let base = if admin.ends_with('/') {
            admin.trim_end_matches('/')
        } else {
            admin.rsplit_once('/').map_or(admin.as_str(), |(b, _)| b)
        };
        let url = format!("{base}/{name}");
        let db = crate::db::connect(&url).await.expect("connect");
        Some(Self {
            admin,
            name,
            url,
            db,
        })
    }

    /// A second, independent pool on the same database ("another instance").
    async fn other_instance(&self) -> Db {
        sqlx::PgPool::connect(&self.url)
            .await
            .expect("connect second pool")
    }

    async fn drop(self) {
        self.db.close().await;
        let pool = sqlx::PgPool::connect(&self.admin)
            .await
            .expect("connect admin");
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            r#"DROP DATABASE IF EXISTS "{}" WITH (FORCE)"#,
            self.name
        )))
        .execute(&pool)
        .await;
    }
}

async fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..200 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for {what}");
}

async fn recv(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Event {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("event within 5 s")
        .expect("event")
}

async fn teammate(db: &Db, email: &str) -> (String, String) {
    let id = models::Teammate::new_id();
    sqlx::query("INSERT INTO teammates (id, name, email, image) VALUES ($1, 'Test', $2, '')")
        .bind(&id)
        .bind(email)
        .execute(db)
        .await
        .unwrap();
    let ws = crate::onboarding::provision_teammate(db, &id, "Test")
        .await
        .unwrap();
    (id, ws)
}

#[tokio::test]
async fn event_bus_and_revocations_across_two_instances() {
    let Some(t) = TempDb::new().await else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    let db_b = t.other_instance().await;
    let rev_a = Revocations::new();
    let rev_b = Revocations::new();
    let a = EventBus::connect_with(&t.db, rev_a.clone());
    let b = EventBus::connect_with(&db_b, rev_b.clone());
    assert_ne!(a.instance_id(), b.instance_id());
    assert!(a.is_shared());
    wait_until("both listeners", || {
        a.stats().listener_connects.load(Ordering::Relaxed) >= 1
            && b.stats().listener_connects.load(Ordering::Relaxed) >= 1
    })
    .await;

    let mut on_a = a.subscribe();
    let mut on_b = b.subscribe();

    // A small event: local fan-out is immediate, B gets it through NOTIFY.
    a.emit(
        "taskUpdated",
        "0ADws",
        "req-1",
        "",
        &json!({ "id": "0BAx", "name": "Hi" }),
    );
    let local = on_a.try_recv().expect("local delivery is immediate");
    assert_eq!(local.request_id, "req-1");
    let remote = recv(&mut on_b).await;
    assert_eq!(remote.topic, "taskUpdated");
    assert_eq!(remote.workspace_id, "0ADws");
    assert_eq!(remote.payload["name"], "Hi");

    // And the other way round.
    b.emit("projectChanged", "0ADws", "req-2", "0AGp", &json!({}));
    assert_eq!(on_b.try_recv().unwrap().request_id, "req-2");
    let back = recv(&mut on_a).await;
    assert_eq!(
        (back.topic.as_str(), back.scope.as_str()),
        ("projectChanged", "0AGp")
    );

    // A payload over the NOTIFY limit travels through the `events` table.
    let big = "x".repeat(20_000);
    a.emit(
        "taskUpdated",
        "0ADws",
        "req-3",
        "",
        &json!({ "description": big }),
    );
    assert_eq!(on_a.try_recv().unwrap().request_id, "req-3");
    let large = recv(&mut on_b).await;
    assert_eq!(large.request_id, "req-3");
    assert_eq!(large.payload["description"].as_str().unwrap().len(), 20_000);
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&t.db)
        .await
        .unwrap();
    assert_eq!(stored, 1);

    // Nothing was delivered twice (A never re-delivers its own events).
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(on_a.try_recv().is_err(), "no echo of A's own events");
    assert!(on_b.try_recv().is_err(), "no duplicates on B");
    assert_eq!(b.stats().received.load(Ordering::Relaxed), 2);
    assert_eq!(a.stats().received.load(Ordering::Relaxed), 1);

    // The listener reconnects after losing its connection.
    let before = b.stats().listener_connects.load(Ordering::Relaxed);
    sqlx::query(
        r#"SELECT pg_terminate_backend(pid) FROM pg_stat_activity
           WHERE datname = current_database() AND query ILIKE 'LISTEN%' AND pid <> pg_backend_pid()"#,
    )
    .execute(&t.db)
    .await
    .unwrap();
    wait_until("listeners to reconnect", || {
        b.stats().listener_connects.load(Ordering::Relaxed) > before
    })
    .await;
    // Give the new LISTEN a moment, then deliver again.
    let mut delivered = false;
    for i in 0..40 {
        a.emit(
            "taskUpdated",
            "0ADws",
            &format!("again-{i}"),
            "",
            &json!({}),
        );
        if let Ok(Ok(e)) = tokio::time::timeout(Duration::from_millis(250), on_b.recv()).await {
            assert!(e.request_id.starts_with("again-"));
            delivered = true;
            break;
        }
    }
    assert!(delivered, "events flow again after a reconnect");

    // Revoking a session in one instance's database blocks its access tokens
    // on the other instance at once (sessions trigger -> NOTIFY -> deny-list).
    let secret = [7u8; 32];
    let keys_a = AuthKeys::with_revocations(&secret, rev_a.clone()).unwrap();
    let keys_b = AuthKeys::with_revocations(&secret, rev_b.clone()).unwrap();
    let (mate, _) = teammate(&t.db, "rev@example.com").await;
    let tokens = auth::create_session(&t.db, &keys_a, &mate, None)
        .await
        .unwrap();
    let claims = keys_b.verify_access_token(&tokens.access_token).unwrap();
    sqlx::query("UPDATE sessions SET revoked_at = now() WHERE id = $1")
        .bind(&claims.sid)
        .execute(&t.db)
        .await
        .unwrap();
    wait_until("instance B to learn the revocation", || {
        keys_b.verify_access_token(&tokens.access_token).is_err()
    })
    .await;
    wait_until("instance A to learn the revocation", || {
        keys_a.verify_access_token(&tokens.access_token).is_err()
    })
    .await;

    // A fresh instance loads recent revocations when it connects.
    let rev_c = Revocations::new();
    let c = EventBus::connect_with(&db_b, rev_c.clone());
    wait_until("instance C to resync", || rev_c.contains(&claims.sid)).await;
    drop(c);

    // Deleting a live session (account deletion) also revokes it.
    let second = auth::create_session(&t.db, &keys_a, &mate, None)
        .await
        .unwrap();
    assert!(keys_b.verify_access_token(&second.access_token).is_ok());
    sqlx::query("DELETE FROM sessions WHERE teammate_id = $1")
        .bind(&mate)
        .execute(&t.db)
        .await
        .unwrap();
    wait_until("deleted session to be refused", || {
        keys_b.verify_access_token(&second.access_token).is_err()
    })
    .await;

    // Large events are pruned by the cleanup job.
    sqlx::query("UPDATE events SET created_at = now() - interval '2 hours'")
        .execute(&t.db)
        .await
        .unwrap();
    let report = super::cleanup::run(&t.db).await.unwrap();
    assert_eq!(report.events, 1);

    drop((a, b));
    db_b.close().await;
    t.drop().await;
}

#[tokio::test]
async fn revoking_locally_is_immediate() {
    let Some(t) = TempDb::new().await else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    // Keys checking the process-wide set, no listener at all: the revoke
    // functions record the revocation themselves.
    let keys = AuthKeys::new(&[9u8; 32]).unwrap();
    let (mate, _) = teammate(&t.db, "local@example.com").await;
    let one = auth::create_session(&t.db, &keys, &mate, None)
        .await
        .unwrap();
    let two = auth::create_session(&t.db, &keys, &mate, None)
        .await
        .unwrap();
    let sid_one = keys.verify_access_token(&one.access_token).unwrap().sid;
    let sid_two = keys.verify_access_token(&two.access_token).unwrap().sid;
    crate::repo::preferences::revoke_session(&t.db, &mate, &sid_one)
        .await
        .unwrap();
    assert!(keys.verify_access_token(&one.access_token).is_err());
    assert!(keys.verify_access_token(&two.access_token).is_ok());
    let n = crate::repo::preferences::revoke_sessions(&t.db, &mate, None)
        .await
        .unwrap();
    assert_eq!(n, 1);
    assert!(keys.verify_access_token(&two.access_token).is_err());
    assert!(Revocations::global().contains(&sid_two));
    t.drop().await;
}

#[tokio::test]
async fn rate_limits_are_shared_between_instances() {
    let Some(t) = TempDb::new().await else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    let db_b = t.other_instance().await;
    const LIMIT: Limit = Limit::new("test", Duration::from_secs(60), 3);
    for _ in 0..2 {
        rate_limit::hit(&t.db, &LIMIT, "a@example.com")
            .await
            .unwrap();
    }
    assert!(
        !rate_limit::exceeded(&db_b, &LIMIT, "a@example.com")
            .await
            .unwrap()
    );
    rate_limit::hit(&db_b, &LIMIT, "a@example.com")
        .await
        .unwrap();
    // Three hits across two instances: both see the limit.
    assert!(
        rate_limit::exceeded(&t.db, &LIMIT, "a@example.com")
            .await
            .unwrap()
    );
    assert!(
        rate_limit::exceeded(&db_b, &LIMIT, "a@example.com")
            .await
            .unwrap()
    );
    // Other keys and buckets are independent.
    assert!(
        !rate_limit::exceeded(&t.db, &LIMIT, "b@example.com")
            .await
            .unwrap()
    );
    const OTHER: Limit = Limit::new("other", Duration::from_secs(60), 3);
    assert!(
        !rate_limit::exceeded(&t.db, &OTHER, "a@example.com")
            .await
            .unwrap()
    );
    // No email addresses are stored.
    let plain: i64 =
        sqlx::query_scalar("SELECT count(*) FROM rate_limit_hits WHERE key_hash LIKE '%@%'")
            .fetch_one(&t.db)
            .await
            .unwrap();
    assert_eq!(plain, 0);
    // The window slides: hits older than it don't count.
    sqlx::query("UPDATE rate_limit_hits SET hit_at = hit_at - interval '2 minutes'")
        .execute(&t.db)
        .await
        .unwrap();
    assert!(
        !rate_limit::exceeded(&db_b, &LIMIT, "a@example.com")
            .await
            .unwrap()
    );
    // Clearing forgets a key; pruning drops day-old rows.
    rate_limit::hit(&t.db, &LIMIT, "a@example.com")
        .await
        .unwrap();
    rate_limit::clear(&db_b, &LIMIT, "a@example.com")
        .await
        .unwrap();
    assert_eq!(
        rate_limit::count(&t.db, &LIMIT, "a@example.com")
            .await
            .unwrap(),
        0
    );
    rate_limit::hit(&t.db, &LIMIT, "c@example.com")
        .await
        .unwrap();
    sqlx::query("UPDATE rate_limit_hits SET hit_at = now() - interval '2 days'")
        .execute(&t.db)
        .await
        .unwrap();
    assert_eq!(rate_limit::prune(&t.db).await.unwrap(), 1);
    db_b.close().await;
    t.drop().await;
}

#[tokio::test]
async fn jobs_run_on_one_instance_at_a_time() {
    let Some(t) = TempDb::new().await else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    let db_b = t.other_instance().await;
    let runs = Arc::new(AtomicUsize::new(0));
    let hour = Duration::from_secs(3600);
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let slow = {
        let db = t.db.clone();
        let runs = runs.clone();
        tokio::spawn(async move {
            jobs::run_exclusive(&db, "sweep", hour, || async move {
                runs.fetch_add(1, Ordering::SeqCst);
                let _ = started_tx.send(());
                tokio::time::sleep(Duration::from_millis(500)).await;
                Ok(42)
            })
            .await
        })
    };
    started_rx.await.unwrap();
    // Instance B: the lock is taken.
    let busy = jobs::run_exclusive(&db_b, "sweep", hour, || async { Ok(0) })
        .await
        .unwrap();
    assert_eq!(busy, JobOutcome::Busy);
    assert_eq!(slow.await.unwrap().unwrap(), JobOutcome::Ran(42));
    // Ran within the interval: not due on any instance.
    let not_due = jobs::run_exclusive(&db_b, "sweep", hour, || async { Ok(0) })
        .await
        .unwrap();
    assert_eq!(not_due, JobOutcome::NotDue);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    // A failing job is recorded and its error returned; the lock is released.
    let failed = jobs::run_exclusive(&db_b, "other", Duration::ZERO, || async {
        Err::<(), _>(crate::Error::Internal("boom".into()))
    })
    .await;
    assert!(failed.is_err());
    let status = jobs::statuses(&t.db).await.unwrap();
    let other = status.iter().find(|s| s.name == "other").unwrap();
    assert_eq!(other.last_ok, Some(false));
    let again = jobs::run_exclusive(&t.db, "other", Duration::ZERO, || async { Ok(1) })
        .await
        .unwrap();
    assert_eq!(again, JobOutcome::Ran(1));
    // Locks held by the pool connections: none left behind.
    let held: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND classid = $1::oid",
    )
    .bind(jobs::LOCK_NAMESPACE as i64)
    .fetch_one(&t.db)
    .await
    .unwrap();
    assert_eq!(held, 0);
    db_b.close().await;
    t.drop().await;
}

#[tokio::test]
async fn purges_deleted_workspaces_after_the_restore_window() {
    let Some(t) = TempDb::new().await else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    let db = &t.db;
    crate::seed::run(db).await.unwrap();
    let demo: String = sqlx::query_scalar("SELECT id FROM teammates WHERE email = $1")
        .bind(crate::seed::teammate::DEMO_EMAIL)
        .fetch_one(db)
        .await
        .unwrap();
    // The demo workspace (projects, tasks, comments, files, activity…).
    let (ws, ws_name): (String, String) = sqlx::query_as(
        r#"SELECT w.id, w.name FROM workspaces w
           ORDER BY (SELECT count(*) FROM projects p WHERE p.workspace_id = w.id) DESC LIMIT 1"#,
    )
    .fetch_one(db)
    .await
    .unwrap();
    // The demo teammate keeps another workspace; an unrelated teammate too.
    crate::repo::collab::admin::create_workspace(db, &demo, "Kept")
        .await
        .unwrap();
    let (other, other_ws) = teammate(db, "other@example.com").await;
    let kept_task = models::Task::new_id();
    sqlx::query(
        "INSERT INTO tasks (id, created_by, name, description) VALUES ($1, $2, 'Keep me', '{}'::jsonb)",
    )
    .bind(&kept_task)
    .bind(&other)
    .execute(db)
    .await
    .unwrap();
    let section: String = sqlx::query_scalar(
        "SELECT id FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = $2 LIMIT 1",
    )
    .bind(&other)
    .bind(&other_ws)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(models::TeammateTask::new_id())
    .bind(&kept_task)
    .bind(&other)
    .bind(&section)
    .bind(&other_ws)
    .execute(db)
    .await
    .unwrap();

    // A stored image of the workspace (with a thumbnail).
    let dir = std::env::temp_dir().join(format!("planio_ops_media_{}", ulid::Ulid::new()));
    let media = Media::local(&dir).unwrap();
    let key = format!("{}.png", ulid::Ulid::new());
    let thumb = format!("thumbs/{}-64.webp", key.trim_end_matches(".png"));
    for k in [&key, &thumb] {
        media
            .storage
            .put(k, bytes::Bytes::from_static(b"bytes"), "image/png")
            .await
            .unwrap();
    }
    sqlx::query(
        r#"INSERT INTO media_objects (key, purpose, workspace_id, uploaded_by, content_type, size, thumbnails)
           VALUES ($1, 'project_cover', $2, $3, 'image/png', 5, $4)"#,
    )
    .bind(&key)
    .bind(&ws)
    .bind(&demo)
    .bind(json!([{ "key": thumb, "width": 64, "height": 64 }]))
    .execute(db)
    .await
    .unwrap();
    assert!(media.storage.exists(&key).await.unwrap());

    let ws_tasks: Vec<String> = sqlx::query_scalar(
        r#"SELECT DISTINCT task_id FROM teammate_tasks WHERE workspace_id = $1
           UNION SELECT pt.task_id FROM project_tasks pt JOIN projects p ON p.id = pt.project_id
                 WHERE p.workspace_id = $1"#,
    )
    .bind(&ws)
    .fetch_all(db)
    .await
    .unwrap();
    assert!(ws_tasks.len() > 5, "the demo workspace has tasks");
    let teammates_before: i64 = sqlx::query_scalar("SELECT count(*) FROM teammates")
        .fetch_one(db)
        .await
        .unwrap();

    crate::repo::collab::admin::delete_workspace(db, &demo, &ws, &ws_name)
        .await
        .unwrap();
    let now = chrono::Utc::now();
    // Still restorable: nothing happens.
    assert_eq!(
        purge::purge_deleted_workspaces(db, Some(&media), now)
            .await
            .unwrap(),
        0
    );
    assert!(
        purge::purge_workspace(db, Some(&media), &ws, now)
            .await
            .is_err()
    );
    // The window ends.
    sqlx::query(
        "UPDATE workspace_deletions SET restore_until = now() - interval '1 minute' WHERE workspace_id = $1",
    )
    .bind(&ws)
    .execute(db)
    .await
    .unwrap();
    assert_eq!(
        purge::purge_deleted_workspaces(db, Some(&media), chrono::Utc::now())
            .await
            .unwrap(),
        1
    );

    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM workspaces WHERE id = $1)")
        .bind(&ws)
        .fetch_one(db)
        .await
        .unwrap();
    assert!(!exists);
    // No table keeps a row of the workspace.
    let tables: Vec<String> = sqlx::query_scalar(
        r#"SELECT table_name::text FROM information_schema.columns
           WHERE table_schema = 'public' AND column_name = 'workspace_id'"#,
    )
    .fetch_all(db)
    .await
    .unwrap();
    for table in tables {
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            r#"SELECT count(*) FROM "{table}" WHERE workspace_id = $1"#
        )))
        .bind(&ws)
        .fetch_one(db)
        .await
        .unwrap();
        assert_eq!(n, 0, "{table} still has rows of the purged workspace");
    }
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks WHERE id = ANY($1)")
        .bind(&ws_tasks)
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(left, 0, "the workspace's tasks are gone");
    for table in [
        "task_feeds",
        "task_files",
        "task_tags",
        "task_collaborators",
    ] {
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            r#"SELECT count(*) FROM "{table}" WHERE task_id = ANY($1)"#
        )))
        .bind(&ws_tasks)
        .fetch_one(db)
        .await
        .unwrap();
        assert_eq!(n, 0, "{table} rows of purged tasks are gone");
    }
    // People and other workspaces stay.
    let teammates_after: i64 = sqlx::query_scalar("SELECT count(*) FROM teammates")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(teammates_before, teammates_after);
    let kept: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tasks WHERE id = $1)")
        .bind(&kept_task)
        .fetch_one(db)
        .await
        .unwrap();
    assert!(kept);
    let kept_ws: i64 = sqlx::query_scalar("SELECT count(*) FROM workspaces")
        .fetch_one(db)
        .await
        .unwrap();
    assert!(kept_ws >= 2);
    // The stored bytes are gone too.
    assert!(!media.storage.exists(&key).await.unwrap());
    assert!(!media.storage.exists(&thumb).await.unwrap());

    let _ = std::fs::remove_dir_all(&dir);
    t.drop().await;
}
