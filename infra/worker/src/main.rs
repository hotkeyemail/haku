//! Runs outbound mail Jobs and publishes the deployment's Sending Connections.

mod catalog;
mod config;
mod test_send;

use std::time::Duration;

use anyhow::Result;
use config::Config;
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::time::{Instant, MissedTickBehavior};
use uuid::Uuid;

/// How often Worker republishes the Sending Connection catalog, so a stale Worker shows within a minute.
const CATALOG_REFRESH_INTERVAL: Duration = Duration::from_secs(30);
/// How long Worker waits for a registry connection, so an outage fails fast instead of hanging.
const REGISTRY_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

#[tokio::main]
async fn main() -> Result<()> {
    let (config, logging) = Config::read()?;
    logging.install()?;
    let worker_id = Uuid::new_v4();
    let registry = PgPoolOptions::new()
        .acquire_timeout(REGISTRY_ACQUIRE_TIMEOUT)
        .connect_with(config.registry.clone())
        .await
        .map_err(|_connection_error| anyhow::anyhow!("cannot connect using HAKU_REGISTRY_URL"))?;

    catalog::publish(&registry, &config.sending, worker_id)
        .await
        .map_err(|_registry_error| {
            anyhow::anyhow!("cannot publish the Sending Connection catalog")
        })?;
    tracing::info!(
        event = "sending.catalog_published",
        %worker_id,
        "published the Sending Connection catalog"
    );

    let worker = test_send::Worker::new(registry.clone(), worker_id, config)?;
    tokio::select! {
        () = refresh_catalog(&registry, &worker, worker_id) => {}
        () = worker.run() => {}
    }
    Ok(())
}

async fn refresh_catalog(registry: &PgPool, worker: &test_send::Worker, worker_id: Uuid) {
    let mut refresh = tokio::time::interval_at(
        Instant::now() + CATALOG_REFRESH_INTERVAL,
        CATALOG_REFRESH_INTERVAL,
    );
    refresh.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        refresh.tick().await;
        if let Err(_registry_error) = catalog::publish(registry, worker.sending(), worker_id).await
        {
            tracing::warn!(
                event = "sending.catalog_refresh_failed",
                %worker_id,
                "could not refresh the Sending Connection catalog"
            );
        }
    }
}
