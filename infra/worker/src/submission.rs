//! Streams prepared Submissions to the active external SMTP connection.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use haku_core::{delivery::TerminalReason, email_address::EmailAddress};
use haku_delivery::{
    BatchOutcome, DeliveryAdapter, DeliveryBatch,
    external_smtp::{ExternalSmtp, SmtpCredentials},
};
use haku_jobs::{
    activation::{ActivationRegistryError, ActivationVerifier, BatchActivation},
    progress::RecipientProgress,
    submission::{
        AttemptOutcome, Checkpointed, Completion, DeliveryClaim, DeliveryQueue, QUEUE_CHANNEL,
        Retry,
    },
    test_send::JobRegistryError,
};
use haku_storage::MessageStorage;
use haku_telemetry::redact::ReplyStage;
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
            log_attempt(&claim, &outcome);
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
            () = authority.cancellation.cancelled() => return failed(ReplyStage::Connect, "claim_lost"),
            result = external_smtp::connect(host, *port, *tls, credentials) => match result {
                Ok(adapter) => adapter,
                Err(SmtpSetupError(stage, reason)) => return failed(stage, reason),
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
            return failed(ReplyStage::Mail, "invalid_envelope_sender");
        };
        let Ok(recipients) = claim
            .recipients
            .iter()
            .map(|address| address.parse::<EmailAddress>())
            .collect::<Result<Vec<_>, _>>()
        else {
            return failed(ReplyStage::Rcpt, "invalid_envelope_recipient");
        };
        let (Ok(key), Ok(message_length)) = (
            claim.message_object.parse(),
            u64::try_from(claim.message_size),
        ) else {
            return failed(ReplyStage::Data, "invalid_message_object_reference");
        };
        let path = self.storage.object_path(claim.instance_id.into(), &key);
        let Ok(mut message) = tokio::fs::File::open(path).await else {
            return failed(ReplyStage::Data, "message_object_unavailable");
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
            BatchOutcome::Recipients(outcomes) => AttemptOutcome::Recipients(outcomes),
            BatchOutcome::RelaySaturated => AttemptOutcome::RelaySaturated,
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

fn failed(stage: ReplyStage, reason: &'static str) -> AttemptOutcome {
    AttemptOutcome::Failed { stage, reason }
}

/// Ends the Jobs whose retry window closed while they waited.
pub(crate) async fn expire(queue: &DeliveryQueue<'_>) {
    let expired = match queue.expire().await {
        Ok(expired) => expired,
        Err(error) => {
            tracing::warn!(
                event = "job.expiry_failed",
                sqlstate = error.sqlstate().as_deref(),
                "could not end expired Submission deliveries"
            );
            return;
        }
    };
    for job in expired {
        let _span = tracing::info_span!(
            "submission_delivery",
            job_id = %job.job_id,
            submission_id = %job.job_id,
            instance_id = %job.instance_id,
        )
        .entered();
        log_completed(&job.completion);
    }
}

/// Reports an exchange as one event for each distinct result, however many recipients share it.
fn log_attempt(claim: &DeliveryClaim, outcome: &AttemptOutcome) {
    match outcome {
        AttemptOutcome::Recipients(_) | AttemptOutcome::Failed { .. } => {
            for (progress, recipient_count) in groups(claim.assess(outcome)) {
                log_group(&progress, recipient_count);
            }
        }
        // No exchange ran. The checkpoint reports these as deferrals.
        AttemptOutcome::DeferredNotReady { .. } | AttemptOutcome::RelaySaturated => {}
    }
}

/// Counts recipients with the same result. Reply text varies by recipient, so it is left out.
fn groups(progress: Vec<RecipientProgress>) -> Vec<(RecipientProgress, usize)> {
    let mut groups = BTreeMap::new();
    for mut recipient in progress {
        recipient.diagnostic.smtp_reply_summary = None;
        let key = (
            recipient.outcome.as_str(),
            recipient.diagnostic.stage.clone(),
            recipient.diagnostic.smtp_code,
            recipient.diagnostic.enhanced_status.clone(),
            recipient.diagnostic.reason.clone(),
        );
        groups.entry(key).or_insert((recipient, 0)).1 += 1;
    }
    groups.into_values().collect()
}

fn log_group(progress: &RecipientProgress, recipient_count: usize) {
    tracing::info!(
        event = "delivery.attempt",
        outcome = progress.outcome.as_str(),
        delivery_uncertain = progress.delivery_uncertain,
        terminal_reason = progress.terminal_reason.map(TerminalReason::as_str),
        stage = progress.diagnostic.stage.as_deref(),
        smtp_code = progress.diagnostic.smtp_code,
        enhanced_status = progress.diagnostic.enhanced_status.as_deref(),
        reason = progress.diagnostic.reason.as_deref(),
        recipient_count,
        "attempted Submission delivery"
    );
}

async fn checkpoint(queue: &DeliveryQueue<'_>, claim: &DeliveryClaim, outcome: &AttemptOutcome) {
    // A response lost after the commit is checked using the same attempt ID.
    let mut result = queue.checkpoint(claim, outcome).await;
    if let Err(error) = &result {
        log_checkpoint_error(error);
        result = queue.checkpoint(claim, outcome).await;
    }
    match result {
        Ok(Some(Checkpointed::Scheduled(retry))) => log_deferred(outcome, &retry),
        Ok(Some(Checkpointed::Completed(completion))) => log_completed(&completion),
        Ok(Some(Checkpointed::Repeated)) => log_repeated(),
        Ok(None) => tracing::warn!(event = "job.claim_lost", "Submission checkpoint was fenced"),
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

fn log_repeated() {
    tracing::info!(
        event = "job.checkpointed",
        "an earlier checkpoint had saved the Submission delivery"
    );
}

fn log_completed(completion: &Completion) {
    tracing::info!(
        event = "job.completed",
        accepted_by_remote = completion.accepted_by_remote,
        confirmed_failed = completion.confirmed_failed,
        retry_exhausted = completion.retry_exhausted,
        unconfirmed = completion.unconfirmed,
        queue_age_ms = completion.queue_age_ms,
        "completed Submission delivery"
    );
}

fn log_deferred(outcome: &AttemptOutcome, retry: &Retry) {
    // A deferral applies to the whole batch. Attempt results are reported by `delivery.attempt`.
    let (deferral, reason) = match outcome {
        AttemptOutcome::DeferredNotReady { reason } => (Some("deferred_not_ready"), Some(*reason)),
        AttemptOutcome::RelaySaturated => (Some("relay_saturated"), None),
        AttemptOutcome::Recipients(_) | AttemptOutcome::Failed { .. } => (None, None),
    };
    tracing::info!(
        event = "job.deferred",
        outcome = deferral,
        reason,
        next_retry_at = retry.next_retry_at,
        retry_delay_s = retry.retry_delay.as_secs(),
        expires_at = retry.expires_at,
        queue_age_ms = retry.queue_age_ms,
        recipient_count = retry.eligible_recipients,
        "deferred Submission delivery"
    );
}
