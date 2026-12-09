//! PostgreSQL hints for changes already committed to an instance database.

use std::time::Duration;

use haku_storage::InstanceId;
use sqlx::{PgPool, postgres::PgListener};
use tokio::{
    sync::broadcast,
    time::{sleep, timeout},
};

/// PostgreSQL `LISTEN`/`NOTIFY` channel used to broadcast instance change hints across Compute processes.
const CHANNEL: &str = "haku_mail_changed";

/// Pause before reconnecting the PostgreSQL listener after a disconnect so Compute does not spin.
const RETRY_DELAY: Duration = Duration::from_secs(2);

/// Best-effort bound on publishing a `NOTIFY` hint so slow PostgreSQL never stalls writes or delivery.
const PUBLISH_TIMEOUT: Duration = Duration::from_millis(250);

/// Maximum wait for a change hint before IMAP IDLE or JMAP `EventSource` re-reads the instance database.
pub(crate) const WAIT_TIMEOUT: Duration = Duration::from_secs(15);

/// Starts one registry listener for all waiting requests in this Compute process.
pub(crate) fn listen(registry: PgPool) -> broadcast::Sender<InstanceId> {
    let (hints, _) = broadcast::channel(64);
    let sender = hints.clone();
    tokio::spawn(async move {
        loop {
            if let Err(error) = forward(&registry, &sender).await {
                tracing::warn!(event = "changes.listener_disconnected", error = %error, "mail change listener disconnected");
            }
            sleep(RETRY_DELAY).await;
        }
    });
    hints
}

async fn forward(
    registry: &PgPool,
    hints: &broadcast::Sender<InstanceId>,
) -> Result<(), sqlx::Error> {
    let mut listener = PgListener::connect_with(registry).await?;
    listener.listen(CHANNEL).await?;
    loop {
        let notification = listener.recv().await?;
        match notification.payload().parse::<uuid::Uuid>() {
            Ok(id) => {
                // With no waiting clients there is nothing to wake.
                let _no_waiters = hints.send(InstanceId::from(id));
            }
            Err(_invalid_id) => tracing::warn!(
                event = "changes.invalid_hint",
                "received an invalid mail change hint"
            ),
        }
    }
}

pub(crate) async fn publish(registry: &PgPool, instance: InstanceId) {
    let result = timeout(
        PUBLISH_TIMEOUT,
        sqlx::query("SELECT pg_notify($1, $2)")
            .bind(CHANNEL)
            .bind(instance.to_string())
            .execute(registry),
    )
    .await;
    if !matches!(result, Ok(Ok(_))) {
        tracing::debug!(event = "changes.hint_unavailable", instance_id = %instance, "mail change hint unavailable");
    }
}
