//! Routing changes forwarded from the registry to every connected Edge.

use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::{Query, State},
};
use haku_contract::{ROUTING_CHANGE_WAIT, RoutingChangeQuery};
use sqlx::{PgPool, postgres::PgListener};
use tokio::{
    sync::watch,
    time::{sleep, timeout},
};
use uuid::Uuid;

use crate::Compute;

/// PostgreSQL channel also used by the registry's domains trigger.
const CHANNEL: &str = "haku_routing_changed";

/// Backoff after losing the registry connection.
const RECONNECT_DELAY: Duration = Duration::from_secs(2);

/// Time allowed to forward a committed account change to other Compute processes.
const PUBLISH_TIMEOUT: Duration = Duration::from_millis(250);

pub(crate) fn listen(registry: PgPool, initial_revision: Uuid) -> watch::Sender<Uuid> {
    let (revision, _) = watch::channel(initial_revision);
    let sender = revision.clone();
    tokio::spawn(async move {
        loop {
            if let Err(error) = forward(&registry, &sender).await {
                tracing::warn!(event = "routing.listener_disconnected", %error, "routing change listener disconnected");
            }
            sleep(RECONNECT_DELAY).await;
        }
    });
    revision
}

async fn forward(registry: &PgPool, revision: &watch::Sender<Uuid>) -> Result<(), sqlx::Error> {
    let mut listener = PgListener::connect_with(registry).await?;
    listener.eager_reconnect(false);
    listener.listen(CHANNEL).await?;
    // The listener may have missed registry changes during startup or reconnection.
    advance(revision);
    while listener.try_recv().await?.is_some() {
        advance(revision);
    }
    Ok(())
}

pub(crate) async fn account_changed(compute: &Compute) {
    advance(&compute.routing_revision);
    if timeout(PUBLISH_TIMEOUT, notify_registry(&compute.registry))
        .await
        .is_err()
    {
        tracing::warn!(
            event = "routing.notification_timed_out",
            "routing change notification timed out"
        );
    }
}

async fn notify_registry(registry: &PgPool) {
    if let Err(error) = sqlx::query("SELECT pg_notify($1, '')")
        .bind(CHANNEL)
        .execute(registry)
        .await
    {
        tracing::warn!(event = "routing.forward_failed", %error, "could not forward routing change through the registry");
    }
}

fn advance(revision: &watch::Sender<Uuid>) {
    revision.send_modify(|current| *current = Uuid::from_u128(current.as_u128().wrapping_add(1)));
}

pub(crate) async fn changes(
    State(compute): State<Arc<Compute>>,
    Query(query): Query<RoutingChangeQuery>,
) -> Json<Uuid> {
    let mut revision = compute.routing_revision.subscribe();
    let current = *revision.borrow_and_update();
    if query.since == Some(current) {
        let _wait = timeout(ROUTING_CHANGE_WAIT, revision.changed()).await;
    }
    let current = *revision.borrow();
    Json(current)
}
