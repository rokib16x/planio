//! The server's periodic jobs. Each runs through
//! `planio_core::repo::ops::jobs::run_exclusive`, so with several instances a
//! job runs on one instance at a time and about once per interval; runs are
//! counted in `/metrics` (`planio_job_run_duration_seconds`).
//!
//! | job | every | what |
//! |---|---|---|
//! | `media_sweep` | 1 h | bytes of task files / links deleted > 1 day ago, unused message images |
//! | `project_trash_purge` | 1 h | projects in the trash for 30 days |
//! | `workspace_purge` | 1 h | deleted workspaces past their 30-day restore window, with their media |
//! | `cleanup` | 1 h | expired sessions, OAuth codes/tokens, invites, rate-limit hits, relayed events |

use std::{future::Future, sync::Arc, time::Duration};

use planio_core::{
    Result,
    db::Db,
    repo::{
        media::{Media, links, messages},
        ops::{
            cleanup,
            jobs::{JobOutcome, run_exclusive},
            purge,
        },
        planning,
        social::files,
    },
};

use super::metrics::Metrics;

const HOUR: Duration = Duration::from_secs(60 * 60);

/// Start every job (first run shortly after startup, then every interval).
pub fn spawn_all(db: Db, media: Arc<Media>, metrics: Arc<Metrics>) {
    {
        let (db, media) = (db.clone(), media.clone());
        spawn(
            "media_sweep",
            HOUR,
            db.clone(),
            metrics.clone(),
            move || {
                let (db, media) = (db.clone(), media.clone());
                async move {
                    let files = files::sweep_deleted(&db, &media, files::DELETED_RETENTION).await?;
                    let links = links::sweep_deleted(&db, &media, files::DELETED_RETENTION).await?;
                    let images =
                        messages::sweep_unused(&db, &media, files::DELETED_RETENTION).await?;
                    Ok(format!(
                        "{files} deleted task files, {links} deleted links, {images} unused message images"
                    ))
                }
            },
        );
    }
    {
        let db = db.clone();
        spawn(
            "project_trash_purge",
            HOUR,
            db.clone(),
            metrics.clone(),
            move || {
                let db = db.clone();
                async move {
                    let n = planning::projects::purge_deleted(&db, chrono::Utc::now()).await?;
                    Ok(format!("{n} trashed projects"))
                }
            },
        );
    }
    {
        let (db, media) = (db.clone(), media.clone());
        spawn(
            "workspace_purge",
            HOUR,
            db.clone(),
            metrics.clone(),
            move || {
                let (db, media) = (db.clone(), media.clone());
                async move {
                    let n = purge::purge_deleted_workspaces(&db, Some(&media), chrono::Utc::now())
                        .await?;
                    Ok(format!("{n} deleted workspaces"))
                }
            },
        );
    }
    {
        let db = db.clone();
        spawn("cleanup", HOUR, db.clone(), metrics, move || {
            let db = db.clone();
            async move {
                let r = cleanup::run(&db).await?;
                Ok(format!("{r:?}"))
            }
        });
    }
}

fn spawn<F, Fut>(name: &'static str, every: Duration, db: Db, metrics: Arc<Metrics>, job: F)
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<String>> + Send,
{
    tokio::spawn(async move {
        // Stagger the first runs a little so instances started together
        // don't all race for the same locks at once.
        tokio::time::sleep(Duration::from_secs(5 + (name.len() as u64 % 7))).await;
        let mut tick = tokio::time::interval(every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            run_once(&db, name, every, &metrics, &job).await;
        }
    });
}

/// One scheduled run (also used by tests).
pub async fn run_once<F, Fut>(
    db: &Db,
    name: &'static str,
    every: Duration,
    metrics: &Metrics,
    job: &F,
) where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<String>>,
{
    let started = std::time::Instant::now();
    let outcome = run_exclusive(db, name, every, job).await;
    let took = started.elapsed();
    match outcome {
        Ok(JobOutcome::Ran(summary)) => {
            metrics.job(name, "ok", took);
            tracing::info!(job = name, took_ms = took.as_millis() as u64, %summary, "job ran");
        }
        Ok(JobOutcome::Busy) => metrics.job(name, "busy", took),
        Ok(JobOutcome::NotDue) => metrics.job(name, "not_due", took),
        Err(e) => {
            metrics.job(name, "error", took);
            tracing::error!(job = name, error = %e, "job failed");
        }
    }
}
