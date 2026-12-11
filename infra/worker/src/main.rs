//! Runs outbound mail Jobs and publishes the deployment's Sending Connections.

mod activation;
mod catalog;
mod claim;
mod config;
mod external_smtp;
mod submission;
mod test_send;
mod updates;

use std::time::Duration;

use anyhow::Result;
use config::Config;
use haku_jobs::activation::ActivationVerifier;
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::{
    sync::Notify,
    time::{Instant, MissedTickBehavior},
};
use uuid::Uuid;

/// How often Worker republishes the Sending Connection catalog and refreshes activation
/// verification, so a stale Worker shows within a minute.
const REFRESH_INTERVAL: Duration = Duration::from_secs(30);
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

    let mut verifier = ActivationVerifier::new(
        registry.clone(),
        worker_id,
        config.sending.loaded_connections(config.relay.is_some()),
    );
    // Before any Job is claimed, every active Sending Activation matches what this process loaded.
    activation::refresh(&mut verifier)
        .await
        .map_err(|_registry_error| anyhow::anyhow!("cannot verify the Sending Activations"))?;

    let worker = test_send::Worker::new(registry.clone(), worker_id, config, verifier)?;
    let wake = Notify::new();
    tokio::select! {
        () = refresh_registry(&registry, &worker, worker_id) => {}
        () = worker.run(&wake) => {}
        () = submission::listen(&registry, &wake) => {}
    }
    Ok(())
}

async fn refresh_registry(registry: &PgPool, worker: &test_send::Worker, worker_id: Uuid) {
    let mut refresh = tokio::time::interval_at(Instant::now() + REFRESH_INTERVAL, REFRESH_INTERVAL);
    refresh.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        refresh.tick().await;
        publish_catalog(registry, worker, worker_id).await;
        verify_activations(worker, worker_id).await;
    }
}

async fn publish_catalog(registry: &PgPool, worker: &test_send::Worker, worker_id: Uuid) {
    if let Err(_registry_error) = catalog::publish(registry, worker.sending(), worker_id).await {
        tracing::warn!(
            event = "sending.catalog_refresh_failed",
            %worker_id,
            "could not refresh the Sending Connection catalog"
        );
    }
}

async fn verify_activations(worker: &test_send::Worker, worker_id: Uuid) {
    if let Err(_registry_error) = worker.submissions.refresh_activations().await {
        tracing::warn!(
            event = "sending.activation_refresh_failed",
            %worker_id,
            "could not verify the Sending Activations"
        );
    }
}
