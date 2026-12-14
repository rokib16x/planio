//! `planio-seed`: fill the lookup tables and the demo workspace.
//!
//! Reads `DATABASE_URL` (and `SEED_DEMO_PASSWORD`, default
//! `planio-demo-password`) from the environment or `.env`, applies pending
//! migrations and seeds. Safe to run repeatedly.

use anyhow::Context;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "planio=info,planio_core=info".into()),
        )
        .init();
    let url = std::env::var("DATABASE_URL").context("DATABASE_URL is not set")?;
    let db = planio_core::db::connect(&url)
        .await
        .context("connect to the database")?;
    planio_core::seed::run(&db).await.context("seed")?;
    println!(
        "Seed complete. Demo login: {}",
        planio_core::seed::teammate::DEMO_EMAIL
    );
    Ok(())
}
