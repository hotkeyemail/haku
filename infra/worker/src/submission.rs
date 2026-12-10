//! Streams prepared Submissions to the active external SMTP connection.

use std::{path::PathBuf, time::Duration};

use haku_core::email_address::EmailAddress;
use haku_delivery::{
    BatchOutcome, DeliveryAdapter, DeliveryBatch, RecipientOutcome,
    external_smtp::{ExternalSmtp, SmtpCredentials},
};
use haku_jobs::{
    activation::{ActivationRegistryError, ActivationVerifier, BatchActivation},
    submission::{AttemptOutcome, DeliveryClaim, DeliveryQueue, QUEUE_CHANNEL},
    test_send::JobRegistryError,
};
use haku_storage::MessageStorage;
use secrecy::SecretString;
use sqlx::{PgPool, postgres::PgListener};
use tokio::{
    sync::{Mutex, Notify},
    time::Instant,
};
use tokio_util::sync::CancellationToken;
use tracing::Instrument as _;

use crate::{
    activation,
    config::{ConnectionSettings, SendingConfig},
    external_smtp::{self, SmtpSetupError},
    test_send::LOCAL_CLAIM_DURATION,
};

/// Pause before reconnecting after the queue listener's connection fails.
const LISTENER_RETRY: Duration = Duration::from_secs(2);

pub(crate) async fn listen(registry: &PgPool, wake: &Notify) {
    loop {
        if let Err(_error) = forward_notifications(registry, wake).await {
            tracing::warn!(
                event = "job.listener_disconnected",
                "queue listener disconnected"
            );
        }
        tokio::time::sleep(LISTENER_RETRY).await;
    }
}

async fn forward_notifications(registry: &PgPool, wake: &Notify) -> Result<(), sqlx::Error> {
    let mut listener = PgListener::connect_with(registry).await?;
    listener.listen(QUEUE_CHANNEL).await?;
    loop {
        let _notification = listener.recv().await?;
        wake.notify_one();
    }
}

pub(crate) struct SubmissionDelivery {
    storage: MessageStorage,
    verifier: Mutex<ActivationVerifier>,
}

impl SubmissionDelivery {
    pub(crate) fn new(directory: PathBuf, verifier: ActivationVerifier) -> Self {
        Self {
            storage: MessageStorage::new(directory),
            verifier: Mutex::new(verifier),
        }
    }

    pub(crate) async fn refresh_activations(&self) -> Result<(), ActivationRegistryError> {
        activation::refresh(&mut *self.verifier.lock().await).await
    }

    pub(crate) async fn attempt(
        &self,
        queue: &DeliveryQueue<'_>,
        sending: &SendingConfig,
        claim: DeliveryClaim,
        claiming_at: Instant,
    ) {
        let span = tracing::info_span!(
            "submission_delivery",
            job_id = %claim.job_id,
            submission_id = %claim.job_id,
            instance_id = %claim.instance_id,
            claim_generation = claim.generation,
            attempt_id = %claim.attempt_id(),
            queue_age_ms = claim.queue_age_ms,
        );
        let cancellation = CancellationToken::new();
        let authority = Authority {
            deadline: claiming_at + LOCAL_CLAIM_DURATION,
            cancellation,
        };
        async {
            tracing::info!(event = "job.claimed", "claimed Submission delivery Job");
            let delivery = self.deliver(queue, sending, &claim, &authority);
            tokio::pin!(delivery);
            let outcome = tokio::select! {
                biased;
                () = tokio::time::sleep_until(authority.deadline) => {
                    authority.cancellation.cancel();
                    delivery.await
                }
                outcome = &mut delivery => outcome,
            };
            checkpoint(queue, &claim, &outcome).await;
        }
        .instrument(span)
        .await;
    }

    async fn deliver(
        &self,
        queue: &DeliveryQueue<'_>,
        sending: &SendingConfig,
        claim: &DeliveryClaim,
        authority: &Authority,
    ) -> AttemptOutcome {
        let connection = match self.batch_connection(queue, claim).await {
            Ok(connection) => connection,
            Err(reason) => return AttemptOutcome::DeferredNotReady { reason },
        };
        let Some(connection) = sending.connection(&connection) else {
            return AttemptOutcome::DeferredNotReady {
                reason: "missing_connection",
            };
        };
        let (
            ConnectionSettings::ExternalSmtp {
                host,
                port,
                tls,
                username,
            },
            Some(password),
        ) = (&connection.settings, &connection.password)
        else {
            return AttemptOutcome::DeferredNotReady {
                reason: "unsupported_connection_kind",
            };
        };
        let credentials =
            SmtpCredentials::new(SecretString::from(username.clone()), password.clone());
        let adapter = tokio::select! {
            biased;
            () = authority.cancellation.cancelled() => return held("claim_lost"),
            result = external_smtp::connect(host, *port, *tls, credentials) => match result {
                Ok(adapter) => adapter,
                Err(SmtpSetupError(_stage, reason)) => return held(reason),
            },
        };
        self.exchange(queue, claim, &adapter, authority).await
    }

    async fn batch_connection(
        &self,
        queue: &DeliveryQueue<'_>,
        claim: &DeliveryClaim,
    ) -> Result<String, &'static str> {
        match queue.owns_domain(claim).await {
            Ok(true) => {}
            Ok(false) => return Err("domain_ownership_changed"),
            Err(_error) => return Err("registry_unavailable"),
        }
        let (decision, verdict) = self
            .verifier
            .lock()
            .await
            .for_batch(&claim.domain, claim.instance_id)
            .await
            .map_err(|_error| "registry_unavailable")?;
        if let Some(verdict) = verdict {
            activation::log_verdict(&verdict);
        }
        match decision {
            BatchActivation::Ready(connection) => Ok(connection),
            BatchActivation::NotReady(reason) => Err(reason.as_str()),
        }
    }

    async fn exchange(
        &self,
        queue: &DeliveryQueue<'_>,
        claim: &DeliveryClaim,
        adapter: &ExternalSmtp,
        authority: &Authority,
    ) -> AttemptOutcome {
        let Ok(sender) = claim.envelope_sender.parse() else {
            return held("invalid_envelope_sender");
        };
        let Ok(recipients) = claim
            .recipients
            .iter()
            .map(|address| address.parse::<EmailAddress>())
            .collect::<Result<Vec<_>, _>>()
        else {
            return held("invalid_envelope_recipient");
        };
        let (Ok(key), Ok(message_length)) = (
            claim.message_object.parse(),
            u64::try_from(claim.message_size),
        ) else {
            return held("invalid_message_object_reference");
        };
        let path = self.storage.object_path(claim.instance_id.into(), &key);
        let Ok(mut message) = tokio::fs::File::open(path).await else {
            return held("message_object_unavailable");
        };
        let batch = DeliveryBatch {
            envelope_sender: Some(&sender),
            recipients: &recipients,
            message: &mut message,
            message_length,
            has_8bit_body: claim.requires_8bit_mime,
            handoff_permission: Box::new(|indices| {
                Box::pin(async move {
                    authority.has_authority()
                        && record_handoff(queue, claim, &indices).await
                        && authority.has_authority()
                })
            }),
            cancellation: &authority.cancellation,
        };
        match adapter.deliver(batch).await {
            BatchOutcome::Recipients(outcomes) => summarize(outcomes, recipients.len()),
            BatchOutcome::RelaySaturated => held("relay_saturated"),
        }
    }
}

struct Authority {
    deadline: Instant,
    cancellation: CancellationToken,
}

impl Authority {
    fn has_authority(&self) -> bool {
        !self.cancellation.is_cancelled() && Instant::now() < self.deadline
    }
}

async fn record_handoff(
    queue: &DeliveryQueue<'_>,
    claim: &DeliveryClaim,
    indices: &[usize],
) -> bool {
    match queue.record_handoff(claim, indices).await {
        Ok(recorded) => recorded,
        Err(error) => {
            tracing::warn!(
                event = "job.handoff_record_failed",
                sqlstate = error.sqlstate().as_deref(),
                "could not confirm possible handoff"
            );
            false
        }
    }
}

fn summarize(outcomes: Vec<RecipientOutcome>, recipient_count: usize) -> AttemptOutcome {
    if recipient_count > 0
        && outcomes.len() == recipient_count
        && outcomes
            .iter()
            .all(|outcome| *outcome == RecipientOutcome::Accepted)
    {
        tracing::info!(
            event = "delivery.attempt",
            outcome = "accepted_by_remote",
            recipient_count,
            "remote SMTP accepted the Submission"
        );
        AttemptOutcome::Delivered
    } else {
        AttemptOutcome::Held {
            reason: "delivery_incomplete",
            outcomes,
        }
    }
}

fn held(reason: &'static str) -> AttemptOutcome {
    AttemptOutcome::Held {
        reason,
        outcomes: Vec::new(),
    }
}

async fn checkpoint(queue: &DeliveryQueue<'_>, claim: &DeliveryClaim, outcome: &AttemptOutcome) {
    // A response lost after the commit is checked using the same attempt ID.
    let mut result = queue.checkpoint(claim, outcome).await;
    if let Err(error) = &result {
        log_checkpoint_error(error);
        result = queue.checkpoint(claim, outcome).await;
    }
    match result {
        Ok(true) => log_checkpoint(outcome, claim.recipients.len()),
        Ok(false) => tracing::warn!(event = "job.claim_lost", "Submission checkpoint was fenced"),
        Err(error) => log_checkpoint_error(&error),
    }
}

fn log_checkpoint_error(error: &JobRegistryError) {
    tracing::warn!(
        event = "job.checkpoint_failed",
        sqlstate = error.sqlstate().as_deref(),
        "could not checkpoint Submission delivery"
    );
}

fn log_checkpoint(outcome: &AttemptOutcome, recipient_count: usize) {
    match outcome {
        AttemptOutcome::Delivered => log_completed(recipient_count),
        AttemptOutcome::DeferredNotReady { reason } => log_deferred(reason),
        AttemptOutcome::Held {
            reason,
            outcomes: _,
        } => log_held(reason),
    }
}

fn log_completed(recipient_count: usize) {
    tracing::info!(
        event = "job.completed",
        accepted_by_remote = recipient_count,
        "completed Submission delivery"
    );
}

fn log_deferred(reason: &str) {
    tracing::info!(
        event = "job.deferred",
        outcome = "deferred_not_ready",
        reason,
        "deferred Submission delivery"
    );
}

fn log_held(reason: &str) {
    tracing::warn!(
        event = "job.delivery_held",
        reason,
        "held Submission delivery"
    );
}
